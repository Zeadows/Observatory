# Engine choices (2026-12-11)

This is a reference, not a commitment. Every stage re-checks its pick when it starts, because
projects change.

The rules come from VISION principles 4 and 11 and the owner's decision to integrate rather
than rebuild:
- a light default
- stronger engines as options
- Observatory connects to engines as separate programs and never re-creates them
- "Fit to this PC" can suggest the engine to use

Licences are listed because they matter. A GPL program used as a separate program does not
change Observatory's licence. Its code is never copied in.

Stars and activity were checked on GitHub on 2026-12-11.

| Area | Default | Options | Stage | Notes |
|---|---|---|---|---|
| Language models | Ollama (MIT) | llama.cpp `llama-server` (MIT): draft models, experts in system RAM; vLLM (Apache-2.0): many requests at once, Linux/WSL; ExLlamaV3 (MIT): fast for one NVIDIA user; Basalt (MIT): Blackwell only | after H6 | Ollama stays native. Others come through one OpenAI-compatible engine option. |
| Image generation | ComfyUI (GPL-3.0, separate program) | stable-diffusion.cpp (MIT): a light built-in "quick image" without ComfyUI | alongside H8 | InvokeAI (Apache-2.0) is an app for people, not an engine. |
| Speech to text | whisper.cpp (MIT) | faster-whisper (MIT, needs Python); Moonshine (fast, mixed licence: check) | voice stage | |
| Text to speech | Kokoro (Apache-2.0) | Piper (fast on CPU; maintained fork is GPL-3.0, separate program); Chatterbox (MIT, expressive, voice cloning) | voice stage | |
| Reading documents | MarkItDown (MIT) | Docling (MIT): tables and layout; Tesseract or PaddleOCR (Apache-2.0): scans; Marker (Apache-2.0 code, model terms restrictive: check) | S16 | |
| Search storage | SQLite FTS5 + sqlite-vec (Apache/MIT) | LanceDB (Apache-2.0): very large collections | S16 | Qdrant (Apache-2.0) is a server, more than one PC needs. |
| Browser control | Playwright (Apache-2.0) | Learn from browser-use (MIT) | H10 | |
| Offline library | OpenZIM MCP (MIT) via MCP | kiwix-serve (GPL-3.0, local HTTP) | MCP, after S16 | libzim is GPL-2.0, so it is never linked in. |
| Live visuals | TiXL over OSC (MIT) | Any OSC-speaking tool | Workflows | Built-in send-only OSC. |
