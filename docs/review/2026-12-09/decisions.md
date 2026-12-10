# Owner decisions (2026-12-09)

These are the owner's rulings on decisions D1–D23 in `00-plan.md` section 5. They are recorded here
as given and **bind every stage**. Approvals cover only what each decision describes. Every other
project safety rule still applies: no new crates beyond these, no expanded permissions, no
undisclosed outbound connections, no windows opened without asking, no real LOCAL import
until backup, restore and migration pass.

## A. Libraries
- **D1, approved.** Use Tauri's official single-instance plugin. Register it first, restore
  and focus the existing window correctly, and test concurrent launches. **Keep independent
  protection against concurrent data writes** (an OS lock on the data directory as well as the
  plugin).
- **D2, approved.** Use `sha2` for SHA-256 checks. Reuse the version already locked where
  possible. No custom cryptography.
- **D3, approved with amendments.** Use Tauri's official native dialog plugin, from Rust only.
  Raising a permission needs explicit confirmation. Approvals are bound to specific scopes and
  actions. Nothing the page or the model controls can bypass them. The native dialog adds
  security; it is not the whole security boundary.

- **D3a — approved (owner, 2026-12-09, follow-up).** The official dialog plugin cannot be added
  alone: it brings `rfd` (MIT), `tauri-plugin-fs` and `tauri-plugin` (official Tauri,
  Apache-2.0 OR MIT) and the macOS-only `objc2-uniform-type-identifiers`. The owner approved
  these as part of D3. Conditions: dialogs called from Rust only; the webview gets no dialog or
  fs permissions; `tauri-plugin-fs` is compiled in but never registered.

## B. Installer and updates
- **D4, amended.** Use `%LOCALAPPDATA%\Programs\Observatory` for fresh installs only if it
  works reliably for interactive, silent and upgrade installs. Otherwise keep the existing
  location. No fragile installer workarounds.
- **D5, approved conditionally.** Keep the optional app-data deletion, unchecked by default.
  Never offer it during upgrades. Refuse junctions, symlinks, unexpected reparse points and
  unsafe paths. **Remove the deletion feature entirely if safe behaviour cannot be
  demonstrated.**
- **D6, approved.** Keep the small installer with Evergreen WebView2. Detect a missing runtime
  properly. Defer a separate offline installer, but keep the ability to build one later.
- **D7, approved.** Manual, versioned releases with SHA-256 checksums, release notes, dependency
  inventories and documented build instructions. Unsigned, for private use only. Prepare for
  Authenticode signing and cryptographically signed updates before wider distribution.
- **D8, deferral approved.** No tray, autostart or background running in 0.1.0. Closing
  Observatory must end the processes, tasks and connections it owns, without stopping
  unrelated services.

## C. Data and storage
- **D9, approved with amendments.** Versioned folder backups with a manifest and SHA-256 checks.
  Required: a backup destination the user chooses, consistent snapshots, a dry-run check before
  restore, a backup taken before restore, restore staged and applied on restart, and rollback.
  Include everything needed to rebuild the app's state. Exclude credentials by default.
- **D10, approved.** A 30-day internal trash with single restore, bulk restore, permanent
  deletion and "empty trash". Explain how long items are kept. Attachments are handled
  correctly.
- **D11, amended.** Smart imports that never destroy anything and only bring in what changed:
  - skip identical conversations
  - append verified new messages when both histories share an identical prefix
  - keep histories that have diverged as separate copies
  - show a preview before committing
  - never create needless duplicates when the same import is repeated
- **D12, approved conditionally.** Keep verified LOCAL v1 compatibility through a dedicated
  compatibility layer. Preserve unknown fields and test the round trip. Don't tie
  Observatory's internals to LOCAL for good.
- **D13, deferral approved.** Keep the current data location. Centralise path resolution so
  other locations can be added safely later. **Let the user choose backup and export
  destinations now.**

## D. AI behaviour and architecture
- **D14, approved.** One bounded local Ollama experiment: synthetic data, an existing small
  model, prompts below, near and above the context limit. Record the version, effective
  context, token counts, truncation and errors. No cloud, no downloads, no personal data.
- **D15, amended.** Manual compaction by default; an optional automatic mode may come later.
  - Original messages are kept for good unless explicitly deleted.
  - Summaries are derived context, not replacements for the history.
  - Show context used, room reserved for the reply, active summaries and excluded messages.
  - Warn before the context overflows. Never discard history silently.
- **D16, approved with amendments.** At most three visible retries, with bounded exponential
  backoff.
  - Retry only failures that are temporary, and only when that is safe.
  - Provide cancel, useful errors and a manual retry.
  - Never duplicate a message or repeat a tool call.
- **D17, approved with stronger enforcement.** Four profiles: Chat Only (default), Chat + Web,
  Coding and Coding + Web.
  - Rust enforces them at the moment a tool runs.
  - Workspace scopes are explicit; read, write and execute are separate permissions; approvals
    last for the session; the default is deny.
  - Models, prompts, skills, plugins and web content can never change their own permissions.
  - Unrestricted shell execution is never described as limited to a folder unless real
    OS-level isolation exists.
- **D18, deferral approved.** Design a search and retrieval interface that isn't tied to one
  provider; prefer optional self-hosted SearXNG.
  - Web access is off by default, and sending data off the machine is explicit.
  - Protect against SSRF and DNS rebinding.
  - Treat retrieved content as untrusted.
- **D19, amended.** Structured logs that protect privacy.
  - Swap paths for %USERPROFILE%, %APPDATA%, workspace aliases or relative paths.
  - Redact credentials, authorisation headers, prompts and personal data by default.
  - More detailed logging is opt-in; logs rotate and have retention limits.
  - Diagnostic exports are cleaned before they are saved.
- **D20, deferral approved, with stronger requirements.** Local MCP first.
  - Explicit approval for each server and each tool; nothing installed or switched on
    automatically; no remote servers at first.
  - Verified executable paths, a minimal environment, time limits, cancellation and process
    clean-up.
  - MCP servers are treated as potentially privileged third-party programs, never called
    sandboxed without OS-level isolation.
- **D21, approved.** A minimal inference-provider abstraction with Ollama as the only real
  implementation.
  - Its capabilities: streaming, cancel, context limits, model discovery, tool calls,
    reasoning, errors and health.
  - Kept separate from agent harnesses, tools and storage.
  - No speculative providers.

## E. Engineering and release
- **D22, approved conditionally.** GitHub Actions on the private repo.
  - Run: fmt, lint, compile, unit and integration tests, and a Windows build check.
  - Pin third-party actions to full commit SHAs and keep workflow permissions minimal.
  - Synthetic fixtures only. Never upload personal data, local config, credentials or private
    logs.
  - Keep matching local commands.
- **D23, amended.** Prepare an isolated Windows Sandbox configuration (`.wsb`) and a full
  installer checklist **for the owner to run**.
  - In the Sandbox: networking and clipboard off where practical; read-only mappings that hold
    only test artifacts.
  - The checklist covers: fresh install, duplicate launch, upgrade, downgrade, reinstall,
    silent install, corrupted data, uninstall and data kept.
  - Agents must not turn on Windows features, ask for admin rights or launch GUI apps without
    separate approval.

## General instruction
Amend the existing plan; don't stack new systems on top. Priorities:
- P0: security, data loss, permission enforcement
- P1: persistence, backup, restore, crash recovery, integrity
- P2: installer, upgrades, process lifecycle, compatibility
- P3: context, inference reliability, error handling
- P4: UI consistency, accessibility, responsiveness, usability
- P5: extensibility, readiness for future integrations

Work in stages that can each be tested on its own, with rollback points and an implementation
ledger (`ledger.md`). Don't declare a release ready until the gates have genuinely passed.
Keep automated checks, manual checks, unresolved defects and untested assumptions clearly
apart.

## Later decisions
- **2026-12-09, egui retirement (asked during S7a).** The owner chose "Remove it now" over
  waiting for their real-window check of the Tauri Monitor. The old egui app is recoverable from
  the tag `rollback/pre-egui-removal` and the branches `master` and `telemetry-stages-0-3`. The
  installer was not affected (it ships only the Tauri app).
- **2026-12-09, first-run setup (owner, after testing 0.1.0).** The app needs a first-launch
  setup that anyone can finish quickly and advanced users can customise or skip entirely.
  1. **Getting Ollama:** offer both a manual path (link and short guide) and a one-click
     install.
  2. **Background services:** Observatory gets one On/Off control that starts and stops
     everything local AI needs (today: Ollama).
  3. **Models:** a basic recommendation, plus a link to https://canirun.ai/ (or similar) and a
     short tutorial on finding a model that fits, then choosing a quant (or a variant such as
     an abliterated model) on Hugging Face.
  4. **Updates:** the owner is considering an auto-update toggle, possibly via GitHub.
  Goal: "clean and simple for basically anyone with any experience level to quickly run
  through the setup and first-run tutorial and be ready to go pretty much right away."
- **2026-12-09, S8b choices (owner, via questions).**
  - **Update host:** a public releases-only GitHub repo (installers, checksums, update info);
    the source repo stays private.
  - **Updater:** Tauri's official `tauri-plugin-updater` is approved (Apache-2.0 OR MIT; lead
    checked the licence on docs.rs, 2.10.x). Default for new users: **check at start-up, then
    ask** before installing; disclosed in setup and switchable off in setup and Settings. Its
    full dependency list and advisories must be checked and listed when it is added. The update
    signing key is the owner's: the owner generates and keeps it, agents never read it.
  - **One-click Ollama install:** download with Windows' built-in `curl.exe` (no new library),
    verify the installer is signed by Ollama before running it, then run Ollama's normal
    (visible) installer for the current user only. No silent install.
- **2026-12-09, S8a: environment variables (for the owner to confirm).**
  S8a reads two environment variables in `app/src-tauri/src/local_ai/detect.rs` only, because
  the brief names them: `PATH` (to find `ollama.exe`) and `OLLAMA_MODELS` (Ollama's models
  folder). VISION principle 5 says "never read … environment variables"; the app already reads a
  few for its own working (`SystemRoot` for Explorer, the log's verbose switch, the self-test
  switches), and these two are of the same kind, but this is a recorded exception for the owner
  to confirm (see HANDOFF, S8a).
- **2026-12-09, owner confirmations.**
  - The S8a reads of `PATH` and `OLLAMA_MODELS` (in `local_ai/detect.rs`) are **approved**.
  - Linux comes **last**, after S8b. First tester: the owner's friend, on a 2017 MacBook Pro
    (Intel, so **x86_64**) freshly running Ubuntu, probably with Ollama already installed, no
    NVIDIA GPU (CPU-only tiers). Target packages: `.deb` and `.AppImage` for
    `x86_64-unknown-linux-gnu`.
  - Release signing: the owner supplies the update key from their USB at release time (path and
    password through a private prompt; the build tool reads it, agents never read it).
- **After 0.2.0 (2026-12-10), owner decisions:**
  - 0.2.0 ships the Linux `.deb` only; the AppImage (bundles GPL libjbig0 and Dazzle-1.0) is
    deferred.
  - Model line-up: the owner approved removing duplicate context-size Ollama entries,
    `llama3.1:8b` and `qwen2.5-coder:14b` (settings backed up in
    `S:\AI\Observatory\ollama-modelfile-backup-2026-12-10`), and downloading and timing
    Qwen4-35B-A3B.
  - Approved app work: S10 (Monitor strip on Chat, "Pop out Monitor" window, model facts on the
    Generation tab); S11 (maths rendering with **KaTeX**, a new vendored MIT dependency, like
    pdf.js); then a UI stage with an integrated title bar (own window buttons; Snap Layouts
    restored in our own Rust code rather than a new plugin; Linux keeps the native bar), one
    sidebar, controls moved into the composer, one status chip, a reading-width setting and
    larger default text on wide screens, side chat closed by default, a centred new-chat
    screen, and a quieter look. A "Monitor keeps running when Observatory closes" tray mode
    comes later.
  - Personalisation (owner, 2026-12-10): part of the UI stage. Settings › Appearance with live
    preview: theme presets and per-colour editing with a readability (contrast) warning, theme
    export/import, font, text size, spacing and density, bounded layout choices (sidebar side
    and folding, chat width, composer chips, status chip place, Monitor strip place), and an
    off-by-default custom CSS box with a Shift-at-start safe mode. Every item has a default and a
    reset. No free drag-and-drop layout editor (fragile, hurts keyboard and screen-reader use).
  - Dependencies (owner, 2026-12-10): **Prism 1.30.0** (MIT) for code colouring, added to S11,
    used only through `Prism.tokenize` (no HTML output, no plugins). **Mermaid** not now: 12.4.1
    is about 131 MB unpacked (the shipped bundle is several MB) and renders SVG markup, so it is
    deferred until diagram replies are common.
  - Appearance editing is visual (owner, 2026-12-10): an "Edit appearance" mode on the live app.
    Hovering outlines an area (sidebar, messages, composer, header, Monitor strip); clicking it
    opens a small panel with only that area's colours, sizes and spacing; changes show
    instantly, with undo/redo, Cancel/Save as a theme. Built on the same design tokens (each
    area lists the tokens it uses), so it stays bounded: no free drag-and-drop.
