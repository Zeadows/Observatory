# Connecting to a server that speaks the OpenAI chat API (2026-12-24, stage 7)

Observatory talks to Ollama. This stage adds a second kind of model server: one I start myself
that answers the OpenAI chat API, first of all llama.cpp's `llama-server`, and by the same route
KoboldCpp, TabbyAPI and others. It opens abilities Ollama doesn't pass through (mixture-of-experts
placement, a draft model of my choice, a cache type per launch) without Observatory managing an
engine. It is off until I add an address, and one connection can be saved.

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
- **Shared machinery.** The HTTP reader, cancel, first-byte and stall timeouts, the retry loop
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

A server is treated as llama-server only when `/props` answers with `build_info`. Without
`/props`, nothing about it is assumed.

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
| Streaming, Stop, timeouts, retries, error text | Same as Ollama |
| Tool calls, with the same checks and corrections | Works. With no `/props` the tools are offered and the server decides |
| Thinking text | Shown from `reasoning_content` |
| Thinking switch | llama-server with a template that has `enable_thinking`; otherwise shown as unavailable |
| Images | When the server says the model sees images; otherwise unavailable |
| Context meter | The server's `n_ctx`; otherwise the "Context length" setting (512 to 1,048,576, default 4,096, with a reset) |
| Tokens and speed | The server's counts and timings; missing ones are unavailable, never 0 |
| Prompt tokens reused from the cache | Shown per request in "What was sent" when reported |
| Summaries, Side Chat, skills, Coding | Work, with another computer's limits when it is one |
| Knowledge | With a server on this PC. On another computer the message is refused, as with Ollama there |
| Branches, Try again on any reply, Replay | Same as Ollama |
| Usage | Counted like any reply |

## What doesn't

| Feature | Why |
|---|---|
| Download, delete, unload, "loaded models" | Observatory doesn't manage the server |
| Changing the context per model, "while gaming" context | Set when the server starts |
| Fit to this PC and the fit dots | The file, placement and memory aren't reported |
| The local model test | It reads Ollama's placement |
| Game mode's unload | It pauses replies and says the server's model was not unloaded. While a server on this PC writes a reply, heavy graphics use alone doesn't start Game mode, since it is probably that server; a full-screen game still does |
| Local AI On/Off | It is Ollama's switch |
| Embeddings for Coding context and Knowledge | They stay on this PC's Ollama, else keyword search |
| Model load time | Not reported |
| The bench | It talks to Ollama only |

## Later options

Saving and restoring slots, reranking, loading and unloading in router mode, a thinking budget
(`thinking_budget_tokens`), exact token counts before sending
(`/v1/chat/completions/input_tokens`), prompt progress (`return_progress`), more than one saved
server, and keys once there is secret storage.
