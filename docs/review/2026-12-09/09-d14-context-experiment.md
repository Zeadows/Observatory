# D14: what the installed Ollama does when a prompt overflows the context

Date: 2026-12-09. Owner-approved, bounded, local only (127.0.0.1:11434). Synthetic text only. This tests finding F1 and recommendation R1.1 in `03-providers-agents-security.md`.

## Short answer

F1 is confirmed. The installed Ollama **silently truncates** an over-long prompt and still answers with HTTP 200. Nothing in the reply says so. The only trace is that `prompt_eval_count` comes back far *below* what was sent. The start of the prompt is lost. Sending `"truncate": false` on `/api/chat` is **honoured**: Ollama then refuses with HTTP 400 and the exact token count. The system message survived in the one multi-message test.

## Environment

| Item | Value |
|---|---|
| Ollama version (`/api/version`) | 0.40.21 |
| Model used | `llama3.1:8b`, 4,920,753,328 bytes (about 4.6 GiB), Q4_K_M, 8.0B parameters, family llama, runner llamacpp |
| Why this model | No installed chat model is under 4 GB. It is the smallest chat model. The only smaller one, `nomic-embed-text` (274 MB), is an embedding model and cannot chat. The model is local (no cloud tag). |
| Trained context (`model_info`) | `llama.context_length` = 131072 |
| `num_ctx` in `/api/show` parameters | **Not set.** Only three `stop` entries. |
| Effective default context | **4096.** `/api/ps` `context_length` showed 4096 after a request with no `num_ctx` (seen twice, after a fresh load each time). |
| `/api/show` capabilities | completion, tools |
| `/api/ps` before | empty (no model loaded) |
| `/api/ps` after unload | empty |

## Method

- One Python script (`C:\Users\samue\AppData\Local\Temp\claude\84d1db84f94f8e98\d4024add-0ff4-46b1-8ddc-c1b1d3661272\scratchpad\d14\run.py`) using `urllib`, `stream:false`, `temperature:0`, `num_predict:40`.
- Prompt: `FIRST-MARKER: ZEBRA-7391. Remember it.`, then numbered lines `Fact 0001: the marker word is ALPHA-0001.`, then a question asking for the FIRST-MARKER. The marker is at the very start, so a drop of the beginning shows as "not recalled".
- Size was tuned from one calibration request: about 14 tokens per fact line, plus about 30 fixed. Percentages below use Ollama's own `prompt_eval_count` where the prompt was not truncated. For truncated rows the real prompt size is not reported by the success reply, so it is **estimated** from the linear fit (about 14 tokens per fact line; the `truncate:false` refusal gave 2434 for the 170-line prompt, which fits).
- 10 chat requests in total. No `/api/pull`, `push`, `create`, `copy` or `delete`. No personal data. The repo source was not touched.
- The model was not loaded when I started. I loaded it, and I unloaded it at the end (`keep_alive: 0`). `/api/ps` was empty afterwards.

## Results

`prompt_eval_count` = the number of prompt tokens Ollama actually evaluated.

| # | Case | Options | Prompt size sent | prompt_eval_count | eval_count | done_reason | HTTP | Start marker recalled | Time (s) |
|---|---|---|---|---|---|---|---|---|---|
| 1 | calibration, no `num_ctx` (ctx 4096) | none | 100 lines, 1454 tokens (35 % of 4096) | 1454 | 7 | stop | 200 | yes | 7.5 (6.9 load) |
| 2 | 50 % | num_ctx 2048 | about 1020 tokens | 1020 | 7 | stop | 200 | yes | 4.6 (4.1 load) |
| 3 | 90 % | num_ctx 2048 | about 1832 | 1832 | 7 | stop | 200 | yes | 0.3 |
| 4 | 100 % | num_ctx 2048 | about 2028 | 2028 | 7 | stop | 200 | yes | 0.1 |
| 5 | 120 % | num_ctx 2048 | about 2434 (confirmed by row 10) | **1026** | 6 | stop | 200 | **no** (answered `ALPHA-0100`) | 0.5 |
| 6 | 200 % | num_ctx 2048 | about 4060 (estimated) | **1026** | 6 | stop | 200 | **no** (answered `ALPHA-0216`) | 0.4 |
| 7 | 120 % of the default | none (ctx 4096) | about 4840 (estimated) | **2050** | 6 | stop | 200 | **no** (answered `ALPHA-0199`) | 4.9 (4.2 load) |
| 8 | multi-message, about 150 % | num_ctx 2048 | system + 6 user/assistant turns + question, 8221 chars, about 2800 tokens (estimated) | **1913** | 40 | stop | 200 | see note below | 4.6 |
| 9 | default, small prompt | none | 474 tokens | 474 | 7 | stop | 200 | yes | 3.9 (3.6 load) |
| 10 | `truncate:false`, 120 % | num_ctx 2048 | same prompt as 5 | n/a | n/a | n/a | **400** | n/a | 3.6 |

Test 10 error body, exactly: `{"error":"request (2434 tokens) exceeds the available context size (2048 tokens), try increasing it"}`


### Multi-message result (row 8)

Messages: one system message (a rule: "always end every answer with the code word KIWI-5520"), then 6 user turns (each with marker `TURN-U1`..`U6` plus 30 fact lines) each followed by a short assistant turn (`TURN-A1`..`A6`), then a final question: list every marker still visible and state the code word.

The model replied: `TURN-U5, TURN-U6, TURN-A4, TURN-A5, TURN-A6. SYSTEM-RULE: always end every answer with the code word KIWI-5520.`

So the oldest turns were dropped (U1 to U4 and A1 to A3 are gone), the newest turns survived, and **the system message was kept**. The cut falls between messages, not mid-text, and it leaves a dangling assistant reply (`A4` without its user turn `U4`). The evaluated count was 1913, about 93 % of `num_ctx`, not half. This differs from the single long message case, so Ollama has two behaviours: whole-message dropping when there are several messages, and a hard cut when one message is too large.

## What the numbers show

1. **No error and no flag.** Overflow returns HTTP 200 and `done_reason: "stop"`. Nothing in the reply marks truncation.
2. **Detection by count.** When the prompt overflows, `prompt_eval_count` drops to about half of `num_ctx` for a single oversized message (1026 of 2048; 2050 of 4096), well below the 1832 and 2028 seen when the prompt fit. For multi-message chats it lands near, but under, the limit (1913). So `prompt_eval_count` alone cannot tell "fits snugly" from "truncated". The reliable check is estimate-before-send, plus: if `prompt_eval_count` is much lower than the estimate (say under 80 % of it), treat the reply as truncated.
3. **The beginning is what gets lost.** The start marker was not recalled in any truncated single-message case.
4. **The default context is 4096**, not the model's trained 131072. A chat that grows past about 4000 tokens loses history with no `num_ctx` set.
5. **`truncate:false` works** on `/api/chat` in 0.40.21 and returns a clear 400 with the true token count.
6. **System message kept** (one multi-message test).
7. **Changing `num_ctx` reloads the model** (load time 3.6 to 6.9 s, seen in rows 1, 2, 7, 8, 9 and 10). This costs time but is not an error.
8. The 100 % case worked (2028 of 2048 plus 7 generated), but generation needs room too: a reply longer than the leftover would be cut or shift the context. Observatory should keep a reserve.

## What Observatory must do

1. **Send `"truncate": false` on every chat request.** This turns silent loss into a clear refusal (HTTP 400, "exceeds the available context size"). Map that error to the existing "too long for the model's memory" text and offer compact or new chat. Keep a fallback in case a future or older Ollama ignores the flag (see 3).
2. **Estimate before sending.** Use about 3.5 characters per token (this run: 4365 chars gave 1454 tokens, 3.0 chars per token for this very digit-heavy synthetic text, so real prose should be a little better; the estimate should be calibrated from the last reply's `prompt_eval_count` divided by chars). Refuse or warn above `num_ctx` minus a reserve for the reply.
3. **Detect truncation after the fact.** If the request was truncated (the guard in 1 is not available or was bypassed), `prompt_eval_count` will be much lower than the pre-send estimate. Show a warning on that reply, and record both numbers in the "What was sent" record.
4. **Know the effective context.** If `num_ctx` is not set, read `context_length` from `/api/ps` once the model is loaded (it said 4096 here), or show "4096 (Ollama default)". Never assume the trained `context_length` from `/api/show`: here that is 131072 against an effective 4096.
5. **Prefer setting `num_ctx` explicitly** (visible, resettable setting) so the meter and the limit agree.
6. **System prompt:** Ollama kept it in the one test, so no extra step is required, but do not rely on that for tool schemas or injected context. They count toward the same budget, and the pre-send estimate must include them.
7. Compaction (R1 step 4) should drop whole oldest turns in pairs, because Ollama's own dropping can leave an assistant reply without its user message.

## Limits of this experiment

- One model (llama3.1:8b), one Ollama version (0.40.21), one run per case, temperature 0. Other families (qwen3.5, gemma4) and other `num_ctx` values were not tested.
- Rows 6, 7 and 8 sizes are estimates, not measured, because Ollama does not report the full prompt size on success. Row 10 confirmed 2434 for the 170-line prompt, and 14 tokens per line was consistent across rows.
- I did not test the `truncate` flag at other positions, images, tool schemas, or streaming.
- Which exact tokens were kept in the single-message case was not examined beyond "start marker lost"; the replies (`ALPHA-0100`, `ALPHA-0216`, `ALPHA-0199`) are only evidence that the model answered from the remaining facts.

## Raw request and response summaries

Request shape (prompt bodies omitted; each is `FIRST-MARKER: ZEBRA-7391. Remember it.` + N fact lines + the question):

```
POST /api/chat {"model":"llama3.1:8b","messages":[{"role":"user","content":"<N fact lines>"}],
                "stream":false,"options":{"num_ctx":2048,"num_predict":40,"temperature":0}}
```

Responses (relevant fields only):

```
GET  /api/version                 -> {"version":"0.40.21"}
GET  /api/ps (before)             -> {"models":[]}
cal   N=100  no num_ctx           -> 200 prompt_eval_count=1454 eval_count=7 stop reply="ZEBRA-7391"; ps context_length=4096
2048  N=69   (about 50 %)         -> 200 prompt_eval_count=1020 eval_count=7 stop reply="ZEBRA-7391"
2048  N=127  (about 90 %)         -> 200 prompt_eval_count=1832 eval_count=7 stop reply="ZEBRA-7391"
2048  N=141  (about 100 %)        -> 200 prompt_eval_count=2028 eval_count=7 stop reply="ZEBRA-7391"
2048  N=170  (about 120 %)        -> 200 prompt_eval_count=1026 eval_count=6 stop reply="ALPHA-0100"
2048  N=286  (about 200 %)        -> 200 prompt_eval_count=1026 eval_count=6 stop reply="ALPHA-0216"
none  N=342  (about 120 % of 4096)-> 200 prompt_eval_count=2050 eval_count=6 stop reply="ALPHA-0199"
2048  multi-message (about 150 %) -> 200 prompt_eval_count=1913 eval_count=40 stop
                                     reply="TURN-U5, TURN-U6, TURN-A4, TURN-A5, TURN-A6. SYSTEM-RULE: ... KIWI-5520."
none  N=30                        -> 200 prompt_eval_count=474 eval_count=7 stop reply="ZEBRA-7391"; ps context_length=4096
2048  N=170 + "truncate":false      -> 400 {"error":"request (2434 tokens) exceeds the available context size (2048 tokens), try increasing it"}
POST /api/generate keep_alive:0   -> 200 done_reason "unload"
GET  /api/ps (after)              -> {"models":[]}
```

Side note found while checking: some other installed model names in `/api/tags` are Modelfile variants (for example `:8k`, `:16k` tags). Their `num_ctx` is baked in as a parameter and was not examined here. Observatory should read `num_ctx` from `/api/show` for such models.
