# Connecting to a server that speaks the OpenAI chat API (2026-12-24, stage 7)

Observatory talks to Ollama. This stage adds a second kind of model server: one I start myself
that answers the OpenAI chat API, first of all llama.cpp's `llama-server`, and by the same route
KoboldCpp, TabbyAPI and others. It opens abilities Ollama doesn't pass through (mixture-of-experts
placement, a draft model of my choice, a cache type per launch) without Observatory managing an
engine. It is off until I add an address, and one connection can be saved.

**Tested only against stand-in servers so far.** No real server has been connected. `llama-server`
is built from its documentation and source. KoboldCpp and TabbyAPI are expected to work, untested.
Everything under "What works" is what the code does and its tests show, not what I have seen a real
server do.

## How it fits the provider boundary (D21)

`InferenceProvider` (`crates/observatory-ollama/src/provider.rs`) gets its second real
implementation, `CompatibleProvider` (`compat.rs`). Until now the streamed turn went around the
trait straight to the Ollama client; now the main chat, Side Chat and summaries all go through
`Destination::provider()`, so there is one path.

- **One neutral body, one last step.** The chat keeps building, checking, trimming and recording
  the same body as before (the shape `/api/chat` takes). `InferenceProvider::wire` turns it into
  the bytes sent. For Ollama that is the body unchanged, byte for byte, and a test holds it there.
  For a compatible server it is a pure translation to `/v1/chat/completions`. "What was sent"
  runs the same translation, so its JSON is what the server received.
- **Shared machinery.** The HTTP reader, cancel, first-byte and stall limits, the retry loop
  (at most three visible attempts, never after the first byte), reply size and tool-call limits
  are the same code for both. Only reading the stream differs (server-sent events, not NDJSON).
- **Never mistaken for Ollama.** A model of this connection has its own id:
  `@server:<address hash>:<name>` on this PC, `@remote-server:<address hash>:<name>` on another
  computer. Ollama's calls (`/api/show`, `/api/ps`, unload, delete, download, fit checks) refuse
  these ids, and `num_ctx`, `keep_alive` and `truncate` are never sent to such a server.

### The translation

| Neutral body | `/v1/chat/completions` |
|---|---|
| `messages[].images` (base64) | `content` parts: `text` and `image_url` with a `data:` address |
| `tool_calls[].function.arguments` (object) | the same arguments as JSON text, with ids `call_1`, `call_2` … in order |
| `role: tool`, `tool_name` | `role: tool` with the matching `tool_call_id` |
| `think: true/false` | `chat_template_kwargs.enable_thinking` |
| `think: "low" / "medium" / "high"` | the same, plus `reasoning_effort` |
| `options.num_predict` | `max_tokens` (left out when it is -1, "no limit") |
| `options.temperature`, `top_p`, `presence_penalty`, `top_k`, `min_p`, `repeat_penalty` | the same names at the top level |
| `format` (a schema, or `"json"`) | `response_format`: `json_schema` with the schema, or `json_object`. Only Workflows sends it |
| `options.num_ctx`, `truncate` | left out: the server's context is set when it starts |
| (nothing) | `stream_options.include_usage: true` |

`top_k`, `min_p` and `repeat_penalty` are not in OpenAI's own API. They are sent only when I changed
them, llama-server accepts them, and another server may ignore them.

## Fields relied on, and where I checked them

llama.cpp, MIT, read at commit `122db2b140d0c1e6d151844e1f643ecc513ea252`:

| Field | Source |
|---|---|
| `GET /v1/models`: `data[].id`, `meta.n_ctx`, `meta.n_ctx_train`, `meta.n_params`, `meta.size`, `architecture.input_modalities` | `tools/server/README.md`, "GET /v1/models" |
| `data[].context_length` (router mode, a model that isn't loaded) | same file, "GET /models", note 3 |
| `GET /props`: `default_generation_settings.n_ctx` (per slot), `modalities.vision`, `chat_template`, `chat_template_caps`, `build_info` | same file, "GET /props"; `server-context.cpp` `get_res_props` |
| `chat_template_caps.supports_tools`, `reasoning_effort_levels` | `common/jinja/caps.cpp` `to_map`, `common/chat.cpp` `common_chat_templates_get_caps` |
| `/props?model=…&autoload=false` (asking must not load a model) | `README.md`, "Routing requests" |
| `chat_template_kwargs.enable_thinking`, `reasoning_effort`, `reasoning_content`, `image_url` | `README.md`, "POST /v1/chat/completions" |
| `usage` and `usage.prompt_tokens_details.cached_tokens`; `timings.cache_n`, `prompt_n`, `prompt_ms`, `predicted_n`, `predicted_ms` | same section, "Timings and context usage"; `server-task.cpp` |
| Last chunks: `finish_reason`, then `choices: []` with `usage`, then `[DONE]` | `server-task.cpp` `to_json_oaicompat_chat_stream` |
| Errors: `error.{code,message,type}`, `exceed_context_size_error` with `n_prompt_tokens` and `n_ctx`, 401 `authentication_error`, 503 while loading | `README.md`, "API errors" and "GET /health"; `server-common.cpp`, `server-task.cpp`, `server-http.cpp` |

A server is called llama-server only when `/props` answers with `build_info`. The context length,
image support and template are read from any `/props` of that shape (KoboldCpp's has no
`build_info`). The context length can also come from `/v1/models`: `meta.n_ctx`, `context_length`
or `max_model_len` (vLLM, TabbyAPI).

## Where servers differ

Read in KoboldCpp's, TabbyAPI's and llama.cpp's own source or documentation; no code was copied.

- **A chat that is too long.** llama-server refuses it. KoboldCpp drops the start of the prompt.
  So no text about a compatible server says that nothing is cut.
- **Quiet replies.** KoboldCpp answers with headers at once, and with tools sends nothing more until
  the whole reply is written. After the headers a server may be quiet for ten stall limits (10
  minutes); after its first text, for one (60 seconds).
- **Errors.** Plain text, an HTML page and FastAPI's `detail` list are shown as text. What was sent
  (`input`) is left out. A `finish_reason` of `error` is a failed reply, and its tool calls don't run.
- **The stream.** An empty `finish_reason` is not an end. Two whole tool calls that share index 0 but
  have different ids are two calls. An event may spread its JSON over several `data:` lines.
- **Repetition penalty.** TabbyAPI wants `repetition_penalty`. llama-server's documentation doesn't
  say unknown fields are ignored, so only its own `repeat_penalty` is sent, and the setting says so.

## Trust model

- **Observatory stays local-only.** Loopback addresses (`127.0.0.0/8`, `::1`, and `localhost`, saved
  as `127.0.0.1`) are accepted directly and count as this PC, like this PC's Ollama. With HTTPS
  `localhost` keeps its name, because its certificate may be for that name only; it still connects
  to loopback and nowhere else. An address may
  end in `/v1`, as other apps ask for it; anything else after the port is refused.
- **Any other computer is "another computer"** for every consent rule, through the same code as
  Ollama on another computer (`remote_ollama.rs`, now written for both kinds of server): the
  history choice, attached files, Read, Change and Run grants that start off and are confirmed
  natively, grants that end with the connection, no workspace map, no automatic compaction. Its
  approval is its own file, `compatible-server-approval.json`, so allowing one server never allows
  the other, even on the same machine.
- **Home-network addresses** (10/8, 172.16/12, 192.168/16, `fc00::/7`) need no network dialog, as
  with Ollama. **Link-local, 100.64/10 (Tailscale and similar) and host names** get the native
  confirmation.
- **Host names are pinned.** Every address the name points to must be local or private when I
  save it. It is looked up before the question and nothing is contacted until I say yes. A name
  that also has a public address (common with IPv6) is refused, and the message gives the number
  to use instead. The machine that is approved is recorded; and each request checks the name again and
  connects only to that machine. This holds for HTTPS too (for Ollama only plain HTTP is pinned),
  because the promise here is stronger: public addresses are never used at all.
- **Public internet addresses and known cloud API hosts are refused**, with the reason, and there
  is no way to confirm past it. So are the addresses where cloud machines hand out their
  credentials, for both kinds of connection.
- **What a server says is bounded.** At most 1,000 models are taken from its list, and a count over
  a billion tokens is treated as not given (from Ollama too).
- **No keys.** There is no secret storage, so no key can be entered. A server that asks for one is
  reported as "needs a key, not supported yet".
- **What I can't see:** a server on my own network can itself pass requests on to a cloud service.
  The settings card says so. A model listed under one of Ollama's cloud names (`…:cloud`,
  `…:120b-cloud`) is left out, because pointing this at Ollama's own `/v1` would otherwise offer it.

## What works

| Feature | On a compatible server |
|---|---|
| Streaming, Stop, timeouts, retries, error text | The code Ollama uses, with a longer wait before the first text |
| Tool calls, with the same checks and corrections | Sent and read. How well depends on the server's parser for the model. With no `/props` the tools are offered and the server decides |
| Thinking text | Shown from `reasoning_content` |
| Thinking switch | When `/props` gives a template with `enable_thinking`, or reports the levels low, medium and high; otherwise shown as unavailable. With levels alone, off may not stop a model that always thinks |
| Images | When the server says the model sees images; otherwise unavailable |
| Context meter | What the server reports; otherwise the "Context length" setting (512 to 1,048,576, with a reset). Its default, 4,096, counts as assumed: the meter says so, and automatic compaction waits until 100% as it does for Ollama's default |
| Tokens and speed | The server's counts and timings; missing ones are unavailable, never 0 |
| Prompt tokens reused from the cache | Shown per request in "What was sent" when reported |
| Summaries, Side Chat, skills, Coding | Work, with another computer's limits when it is one |
| Knowledge | With a server on this PC. On another computer the message is refused, as with Ollama there |
| Plug-ins (D20) | With a server on this PC. On another computer they are never offered, as with Ollama there |
| Branches, Try again on any reply, Replay | The same code; nothing in them is Ollama's |
| Usage | Counted like any reply |

## What doesn't

| Feature | Why |
|---|---|
| Download, delete, unload, "loaded models" | Observatory doesn't manage the server |
| Changing the context per model, "while gaming" context | Set when the server starts |
| Fit to this PC and the fit dots | The file, placement and memory aren't reported |
| The local model test | It reads Ollama's placement |
| Game mode's unload | It pauses replies and says the server's model was not unloaded. While a server on this PC writes a reply, only a full-screen game or the program in front counts, since the server itself keeps the graphics card busy. A game in a window behind another one is missed until the reply ends |
| Local AI On/Off | It is Ollama's switch |
| Embeddings for Coding context and Knowledge | They stay on this PC's Ollama, else keyword search |
| Model load time | Not reported |
| The bench | It talks to Ollama only |

## Later options

Saving and restoring slots, reranking, loading and unloading in router mode, a thinking budget
(`thinking_budget_tokens`), exact token counts before sending
(`/v1/chat/completions/input_tokens`), prompt progress (`return_progress`), more than one saved
server, and keys once there is secret storage.
