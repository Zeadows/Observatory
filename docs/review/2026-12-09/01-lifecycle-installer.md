# Review 01: installer and application lifecycle

Discovery only. Nothing in the source, config or tests was changed. Repository
`S:\AI\Observatory\rust-observatory`, branch `phase0-tauri-spike` at `e840e44`, 2026-12-09.

Scope: the NSIS installer, single instance, shutdown and crash recovery, updates and releases,
tray and autostart, and version numbers.

---

## 1. Current state (with evidence)

### 1.1 Toolchain actually in use

| Item | Value | Evidence |
|---|---|---|
| tauri | `=2.13.0` | `app/src-tauri/Cargo.toml:14` |
| tauri-build | `=2.8.0` | `app/src-tauri/Cargo.toml:20` |
| cargo-tauri | 2.13.0, global install, **not pinned by the repo** | `cargo tauri --version` -> `tauri-cli 2.13.0`; `~/.cargo/bin/cargo-tauri.exe` |
| tauri-bundler / tauri-utils | 2.11.0 / 2.11.0 | `~/.cargo/registry/src/index.crates.io-*/tauri-bundler-2.11.0`, `tauri-utils-2.11.0` |
| NSIS | 3.13, nsis_tauri_utils 0.6.1 | `%LOCALAPPDATA%\tauri\NSIS-3.13`, `...\NSIS-plugins\nsis_tauri_utils-0.6.1` |
| rustc | 1.100.1 | `rustc --version` |
| WebView2 bootstrapper or offline installer cached | **no** | `%LOCALAPPDATA%\tauri` contains only NSIS and the plugin |

### 1.2 Installer config and the generated script

`app/src-tauri/tauri.conf.json` (bundle section): `targets: ["nsis"]`, `publisher: "zead"`,
`resources` = LICENSE-MIT, LICENSE-APACHE, THIRD-PARTY-NOTICES.md, and
`windows.nsis = { installMode: "currentUser", displayLanguageSelector: false, installerIcon }`.
No `webviewInstallMode`, `installerHooks`, `template`, `startMenuFolder`, `customLanguageFiles`,
`allowDowngrades`, `signCommand` or `certificateThumbprint`.

Generated script `target/release/nsis/x64/installer.nsi` (547 lines, matches the 2026-12-09
05:49 build of `target/release/bundle/nsis/Observatory_0.0.1_x64-setup.exe`, 4,541,448 bytes,
SHA-256 `26FDA1FF8D17BB858BAD4AA88578F04494C4EAE6035B26A0ABE34E0A7888265E`):

- **Install dir.** `installer.nsi:335-336` sets `$INSTDIR = $LOCALAPPDATA\${PRODUCTNAME}`, i.e.
  `%LOCALAPPDATA%\Observatory`, then `:339` calls `RestorePreviousInstallLocation`. `/D=` wins
  (`:317-320`, `:637-642`).
- **Previous location.** `:413` writes `HKCU\Software\zead\Observatory` (default value) =
  `$INSTDIR`. `RestorePreviousInstallLocation` (`:644-646`) reads it back, so a later installer
  reuses the old folder. The key is only removed when the uninstaller's "delete app data" box
  is ticked (`:599`).
- **Add/Remove Programs.** `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Observatory`
  with DisplayName, DisplayIcon (the exe), DisplayVersion `0.0.1`, Publisher `zead`,
  InstallLocation, UninstallString, NoModify, NoRepair, EstimatedSize, MainBinaryName
  (`:422-444`). No `URLInfoAbout`/`HelpLink` because `HOMEPAGE` is empty (`:46`, `:446`).
- **Shortcuts.** Start menu `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Observatory.lnk`
  always (`:453-455`, `shortcuts.nsh:54`), with AppUserModelID set. Desktop shortcut through the
  finish page's "Create desktop shortcut" box (`:255-257`), or automatically for `/P` and `/S`
  (`:459-462`); `/NS` suppresses both. "Run Observatory" on the finish page runs it as the user
  (`:268-270`).
- **Running app.** `CheckIfAppIsRunning` (`process.nsh`) uses the Restart Manager and offers to
  **force-kill** the running app (`RmShutdown ... RmForceShutdown`) on install and uninstall
  (`:392`, `:525`).
- **Reinstall/upgrade/downgrade.** `pages/reinstall.nsh`: semver compare of `${VERSION}` with
  `DisplayVersion` via `nsis_tauri_utils::SemverCompare`. Same version: "Add/Reinstall" (default)
  or "Uninstall". Upgrade or downgrade: **"Uninstall before installing" is the default radio**,
  "Do not uninstall" second. Choosing uninstall runs the *old* `uninstall.exe _?=<dir>` with no
  `/UPDATE` and no `/P` in GUI mode (`reinstall.nsh`, `PageLeaveReinstall`), so the old
  uninstaller's confirm page, with its "Delete the application data" box, is shown in the middle
  of an upgrade. `ALLOWDOWNGRADES` is `"true"` (`:59`), so downgrades are allowed everywhere.
- **`/UPDATE`.** Installer: skips the reinstall page's uninstall and the WebView2 install
  (`reinstall.nsh`, `webview2.nsh`). Uninstaller: keeps shortcuts, the autostart value and app
  data (`:549`, `:590`, `:596-597`), and auto-closes.
- **Uninstall removes** only the files it installed, then `RMDir "$INSTDIR"` *without* `/r`
  (`:529-546`), so stray files in the install folder survive. It always deletes
  `HKCU\...\Run\Observatory` (`:591`) unless `/UPDATE`.
- **Delete app data box** (`pages/uninstall-confirm.nsh`, text "Delete the application data",
  unticked unless `/DELETEAPPDATA`). When ticked and not `/UPDATE` (`:596-610`):
  - `DeleteRegKey HKCU "Software\zead\Observatory"`, `/ifempty` on `Software\zead`, and the
    "Installer Language" value.
  - `RmDir /r "$APPDATA\com.zead.observatory"`: chats, uploads, skills, exports, logs,
    `settings.json`, `skills-audit.jsonl` (README "Where your data lives").
  - `RmDir /r "$LOCALAPPDATA\com.zead.observatory"`: the WebView2 profile (`EBWebView`, which
    holds `localStorage`: cached theme, `monitor.fitCharts`, last tab).
  - `${BUNDLEID}` is a compile-time constant (`com.zead.observatory`, `:55`), so the *path* can
    never be empty, a drive root or the install folder (`%LOCALAPPDATA%\Observatory`, a different
    name). See finding F3 for links inside those folders.
- **WebView2.** `INSTALLWEBVIEW2MODE "downloadBootstrapper"` (`:61`): if no runtime is found in
  HKLM/HKCU EdgeUpdate, `NSISdl::download https://go.microsoft.com/fwlink/p/?LinkId=2124703`
  then runs it `/silent /install`; failure aborts the install (`webview2.nsh`). No minimum
  WebView2 version is set (`:65`).
- **Signing.** `Get-AuthenticodeSignature` -> `installer: NotSigned`, `exe: NotSigned`.
  `UNINSTALLERSIGNCOMMAND ""` (`:70`).

### 1.3 What Tauri 2.11/2.13 supports for the install folder

Read from `tauri-utils-2.11.0/src/config.rs` (`NsisConfig`) and
`tauri-bundler-2.11.0/src/bundle/windows/nsis/{mod.rs,installer.nsi}`:

- **No config key** sets the install folder. The template hard-codes
  `StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCTNAME}"` (bundler template line 351). The official docs
  page (v2.tauri.app/distribute/windows-installer) only says per-user installs go to
  `%LOCALAPPDATA%`.
- **`installerHooks`** (`.nsh`): included at top level (template lines 48-49), *after* the MUI2
  includes and *before* any page or `.onInit`. Only `NSIS_HOOK_PREINSTALL`, `POSTINSTALL`,
  `PREUNINSTALL`, `POSTUNINSTALL` and `PREFINISHPAGE` are called. PREINSTALL runs inside
  `Section Install` after the directory page, so it is too late to change the default folder.
  Because the hook file is included before the first MUI page macro, it *can* define
  `MUI_CUSTOMFUNCTION_GUIINIT`; MUI2's `.onGUIInit` calls it
  (`NSIS-3.13/Contrib/Modern UI 2/Interface.nsh:291-300`), which runs after `.onInit` and before
  the first page. That is enough for GUI installs but not for `/S` silent installs (no GUI init).
  Defines such as `${PRODUCTNAME}` are not yet defined at that point, so the hook must use
  literals.
- **`template`** (`bundle.windows.nsis.template`): a full handlebars copy of `installer.nsi`
  (mod.rs:442, 741-745). Supported and documented, but it must be re-synced on every bundler
  upgrade.
- Old upstream issue tauri-apps/tauri#6928 is about the per-user default and `/D`; no config
  key was added since.

### 1.4 Single instance today

- Nothing prevents a second process. `main.rs` registers no plugin (`main.rs:85-243`), and the
  doc comment at `main.rs:6-7` confirms "No shell, filesystem or HTTP plugin is enabled".
- Per-chat locks are in-process only: `ChatLocks` (`crates/observatory-chats/src/store.rs`,
  after line 527) is a `Mutex<HashSet>` + `Condvar`. Settings use one in-process mutex around
  read-modify-write (`crates/observatory-chats/src/settings.rs` `update`, ~line 417).
- A second instance would also start its own sampler and **a second `nvidia-smi -lms 1000`**,
  its own log writer (rotation by rename while the other process appends), and on first start
  both race on `skills.seeding` (`app/src-tauri/src/skills/store.rs:724-748` removes and refills
  the same temporary folder).

### 1.5 Shutdown and crash behaviour today

- `main.rs:245-253`: `app.run(...)` handles only `RunEvent::Exit`, logs `shutdown` and removes
  the self-test scratch folder. No `ExitRequested` or `CloseRequested` handling.
- Tauri's `App::run` "never returns. When the application finishes, the process is exited
  directly using `std::process::exit`" (`tauri-2.13.0/src/app.rs:1454`). `cleanup_before_exit`
  (`app.rs:1218-1230`) only clears tray icons, resource tables and hides windows. **Managed state
  is never dropped**, so:
  - `TelemetryBridge`'s drop order (`telemetry/bridge.rs:118-119`) and the module doc "it stops
    and joins when the app exits" (`telemetry/bridge.rs:3-4`) do not happen in practice. The
    sampler and GPU threads die with the process.
  - `GpuMonitor::drop` (`crates/observatory-core/src/gpu.rs:216`, kill child, join worker) never
    runs. **nvidia-smi is still killed**, because Windows closes the process-wide kill-on-close
    Job Object handle at process exit (`crates/observatory-core/src/child.rs:1-14`, `:127-133`;
    test `closing_the_job_kills_its_processes`). HANDOFF records "no `nvidia-smi.exe` may remain"
    as a post-run check.
- **In-flight chat replies.** Each reply runs on a detached `chat-turn` thread
  (`chat/service/turn.rs:127-129`). The reply is written to disk **once, at the end**
  (`turn.rs:475`). On window close the thread is neither cancelled nor awaited; the process exits
  and the partial reply is lost. The user message was already saved, so the chat reopens with an
  unanswered question. The Ollama TCP connection closes with the process (Ollama should stop
  generating on disconnect; not verified here, Ollama was not contacted). Side chat is never
  saved, by design.
- **Writes.** All chat, upload, settings and skill writes go through `write_atomic`
  (`crates/observatory-chats/src/store.rs:504-527`): `fs::write(<name>.<8 hex>.tmp)` then
  `fs::rename`, retried on sharing violations. There is **no `sync_all`** before the rename. A
  crash or kill between write and rename leaves `<id>.json.<hex>.tmp`. **Nothing sweeps these
  files** (grep for `.tmp` in `crates/observatory-chats/src`: only the writer and the tests that
  prove import ignores them). A half-done first-run seeding leaves `skills.seeding`, which the
  next start removes (`skills/store.rs:734`).
- **Crash log.** `applog::install_panic_hook` (`applog.rs:221-243`) logs Rust panics with thread
  and location. It is installed inside `setup` *after* `app_data_dir()` and `Logger::open`
  (`main.rs:148-153`). A setup error panics with "Failed to setup app" (`tauri app.rs:1533`);
  with `windows_subsystem = "windows"` (`main.rs:20`) nothing is visible and, if it happens
  before line 153, nothing is logged. Native crashes (access violation, WebView2 renderer or
  browser process crash) are not recorded. Exit codes are not logged.

### 1.6 Versions

`0.0.1` is written by hand in six places: `Cargo.toml:3` (root egui crate),
`crates/observatory-core/Cargo.toml`, `crates/observatory-ollama/Cargo.toml`,
`crates/observatory-chats/Cargo.toml`, `app/src-tauri/Cargo.toml:3`, `tauri.conf.json:4`, plus
the README title and `app/preview/mock.js:620`. The installer uses `tauri.conf.json`'s version.
The app shows `env!("CARGO_PKG_VERSION")` of the app crate (`main.rs:156`, `:167`,
`diag/bridge.rs`). These two can drift. No `[workspace.package]`. tauri-utils documents that if
`version` is removed from `tauri.conf.json` "the version number from `Cargo.toml` is used".
`git tag --list "v*"`: none. No CHANGELOG, no release notes, no checksum file, no CI.

### 1.7 Commands run (all read-only)

```
git log --oneline -1                    -> e840e44 Handoff: milestone tags, installer, ...
cargo tauri --version                   -> tauri-cli 2.13.0
rustc --version                         -> rustc 1.100.1 (20ddd0171 2026-11-25)
cargo tree -p observatory-app --offline -e features -i tokio --target x86_64-pc-windows-msvc
                                        -> tokio 1.54.1 used by tauri (io-util, ...), no "net"
cargo tree -p observatory-app --offline -e normal --target x86_64-pc-windows-msvc -i mio
                                        -> "nothing to print" (mio not in today's Windows build)
Select-String Cargo.lock (name lines)   -> mio 1.2.5, socket2 0.6.5, tokio 1.54.1,
                                           thiserror 2.0.21, tracing 0.1.44, serde_json 1.0.157,
                                           semver 1.0.28, zbus 5.19.0, windows-sys 0.61.2,
                                           tray-icon 0.27.0, muda 0.22.2, winreg 0.56.0;
                                           no tauri-plugin-* at all
Test-Path ~/.cargo/registry/{src,cache}/.../<crate>  -> all of the above cached (src and .crate)
Get-AuthenticodeSignature               -> installer NotSigned, exe NotSigned
Get-FileHash -Algorithm SHA256 <setup>  -> 26FDA1FF...888265E
```

The installer and the app were not run. Ollama was not contacted.

---

## 2. Findings

| ID | Severity | Finding |
|---|---|---|
| F1 | **high** | **No single-instance guard.** Two processes share `%APPDATA%\com.zead.observatory`. Chat, settings and skill updates are read-modify-write under in-process locks only, so the last writer silently wins (lost messages, lost settings changes). Two nvidia-smi loops, interleaved log rotation, a first-run race on `skills.seeding`. Reaching it is easy: Start menu plus desktop shortcut, the installer's "Run Observatory" while the app is open, or a double-click. |
| F2 | **high** | **Upgrades open the old uninstaller with "Delete the application data" one click away.** On an upgrade or downgrade the default radio is "Uninstall before installing"; the old `uninstall.exe` runs in GUI mode without `/UPDATE`, showing the confirm page with the box. Ticking it during an upgrade deletes every chat. The uninstaller that runs is the one shipped with the *installed* version, so a fix only protects upgrades *from* the first build that carries it. |
| F3 | **medium** | **"Delete app data" follows links.** NSIS `RMDir /r` recursion (`myDelete` in `Source/exehead/util.c`) recurses into any entry reported as `FILE_ATTRIBUTE_DIRECTORY` and has no `FILE_ATTRIBUTE_REPARSE_POINT` check (read from source via the web, not tested). If the owner ever turns `chats` or `uploads` (or the whole `com.zead.observatory` folder) into a junction to another drive, a common way to move data, the box deletes the files **in the target**. The app itself never creates links, and import refuses them, but nothing stops a user-made one. Otherwise the two paths are fixed constants and cannot reach other folders. |
| F4 | **medium** | **Closing the window loses a reply that is still streaming.** The `chat-turn` thread is detached and saves only at the end (`turn.rs:127-129`, `:475`); there is no close or exit handler (`main.rs:245-253`). Stop already saves partial text with `stopped: true`; exit does not. Also the installer's force-kill (Restart Manager) on upgrade has the same effect. |
| F5 | **medium** | **Start-up failures are silent.** A setup error panics in Tauri's event loop; the release build has no console, and errors before `Logger::open` (`main.rs:148-151`) are not logged. The user sees nothing happen. |
| F6 | **medium** | **Default install folder is `%LOCALAPPDATA%\Observatory`,** not the Windows convention `%LOCALAPPDATA%\Programs\Observatory` (FOLDERID_UserProgramFiles). Cosmetic but visible in the folder tree; Tauri has no config key, only a hook trick (GUI only) or a full custom template. Previous-location reuse means a later change only affects new installs unless migrated. |
| F7 | **medium** | **Installer needs the internet when WebView2 is missing** (`downloadBootstrapper`); with no network it aborts with "Failed to install WebView2". Windows 11 ships WebView2, so on the owner's machine this path is not taken, but it contradicts VISION principle 1 for any fresh or offline machine. The offline options are not cached locally, so switching needs one online build. |
| F8 | **low** | **Stale `*.json.<hex>.tmp` files are never cleaned** after a crash or kill between write and rename; they count toward Usage and sit beside chats forever. |
| F9 | **low** | **No `fsync` before rename** in `write_atomic`. On power loss NTFS can keep the rename while the data blocks were not flushed, leaving a zero-filled or empty chat file, which the list then shows as damaged. LOCAL behaves the same, so this is parity, not a regression. |
| F10 | **low** | **Docs claim a shutdown that never happens.** `telemetry/bridge.rs:3-4` and `:118-119` say the sampler stops and joins and nvidia-smi is killed by drop order at exit; in reality `std::process::exit` skips drops and the Job Object does the killing. Harmless today, misleading for the next agent. |
| F11 | **low** | **Unsigned builds.** Downloaded copies (Mark of the Web) get SmartScreen "Windows protected your PC" (More info, Run anyway); Windows 11 Smart App Control in enforcement mode can block unsigned apps outright. Locally built copies have no Mark of the Web, so the owner is not affected today. |
| F12 | **low** | **Version in six hand-edited places;** installer version (tauri.conf.json) and shown version (Cargo) can drift. No tags, release notes or checksums. |
| F13 | **low** | **Build tooling not pinned.** `cargo-tauri` is a global install; a different CLI/bundler version changes the generated installer (and would break a custom template). Nothing records which CLI built a release. |
| F14 | **low** | **Uninstall text is vague.** "Delete the application data" does not say it means every chat, upload, skill and setting, and that it cannot be undone. |

Not a finding (checked): the uninstaller's `RMDir "$INSTDIR"` is non-recursive, so a custom
`/D=` folder is never wiped; the autostart value name it removes (`HKCU\...\Run\Observatory`)
is the one a future autostart must use; nvidia-smi cannot be orphaned by an ordinary exit or a
crash (Job Object), except for the documented microsecond window in `child.rs:11-12`.

---

## 3. Recommendations

### R1. Single instance: use `tauri-plugin-single-instance` 2.5.5 (fixes F1)

**Research.**
- Latest 2.x: **2.5.5** (2026-10-28); 3.0.0-alpha.3 is for Tauri 3. Depends on `tauri ^2.12`,
  compatible with the pinned `=2.13.0`. MSRV 1.94 (local 1.100.1). Licence **Apache-2.0 OR
  MIT** (crates.io API).
- Dependencies (crates.io `/2.5.5/dependencies`): `serde`, `serde_json`, `thiserror ^2`,
  `tokio ^1` with feature `net`, `tracing ^0.1`, `windows-sys ^0.61` (Windows; adds features
  `Win32_System_DataExchange`, `Win32_UI_WindowsAndMessaging`, `Win32_System_LibraryLoader`,
  `Win32_Graphics_Gdi` on top of ones already used), `zbus ^5.9` (Linux only), optional
  `semver` and `tauri-plugin-deep-link` (off by default).
- **New Cargo.lock entries: exactly one, `tauri-plugin-single-instance 2.5.5`.** Every other
  dependency is already locked and cached in `~/.cargo/registry` (src and `.crate`). Enabling
  tokio's `net` pulls `mio 1.2.5` and `socket2 0.6.5` into the Windows build for the first
  time; both are already in the lockfile (another target) and cached. **The plugin crate itself
  is not cached**: one online `cargo fetch` is needed, after which offline builds work.
- RustSec: no advisory. `rustsec.org/packages/tauri-plugin-single-instance.html` returns 404
  (RustSec only has pages for crates with advisories); OSV search showed no results. Re-run
  `cargo audit` once the crate is fetched, if `cargo-audit` is available (it is not installed
  now; installing it is the owner's call).
- How it works on Windows (plugin source, `platform_impl/windows.rs`): a named mutex
  `"{identifier}-sim"` (`com.zead.observatory-sim`, session-local namespace), a hidden message
  window `"{identifier}-sic"/"-siw"`. A second instance finds that window (40 x 25 ms), calls
  `AllowSetForegroundWindow` for the first process, sends cwd + args with `WM_COPYDATA`, then
  `cleanup_before_exit()` and `std::process::exit(0)`. The callback runs in the first instance.
- Official docs: "must be the first one to be registered"; focus the existing window from the
  callback.

**Alternative without a new crate:** `CreateMutexW` from `windows-sys 0.61.2`
(`Win32_System_Threading` is already enabled in `observatory-core`). Detecting a second instance
is ~20 lines. Bringing the first window forward is the hard part: the second process must find
it. `FindWindowW` by the title "Observatory" is unsafe on this machine (an Explorer window on
`S:\AI\Observatory` has the same title) and Tao's window class is generic, so a robust version
needs its own hidden message window and `WM_COPYDATA` handling, i.e. re-implementing the plugin
(~150 lines of unsafe Win32 to own and test). A lock file instead of a mutex adds stale-lock
cleanup after crashes.

| | Plugin | Hand-rolled mutex |
|---|---|---|
| New crates | 1 (official, Apache-2.0 OR MIT) | 0 |
| Focus existing window | yes, documented | needs own message window |
| Unsafe code to own | none | ~150 lines |
| Online step | one `cargo fetch` | none |
| Maintenance | upstream fixes (several Windows race fixes in 2.5.x) | ours |

**Recommendation: the plugin.** It is the project's own platform's official answer, adds one
crate, and the hand-rolled version that also focuses the window is the same code written again.

- **Effort:** small (half a day with tests and docs).
- **Dependencies:** owner approval for one new crate and one online `cargo fetch`; update
  `THIRD-PARTY-NOTICES.md`.
- **Design notes:** register first on the builder, only when **not** in self-test mode
  (otherwise a self-test run while the owner's app is open would exit at once as a "second
  instance"; the chat self-test uses temp data anyway). Callback: `unminimize()`, `show()`,
  `set_focus()` on `"main"`, and one log line ("second launch: focused the window"). Ignore the
  forwarded args (none are used today); never log them.
- **Risks:** the second process exits 0 even if forwarding failed (plugin behaviour); a stuck
  first instance blocks new launches until it is killed (Task Manager), which is the correct
  trade for data safety. Mutex is per Windows session, which is fine because data is per user.
- **Acceptance criteria:** a second launch exits within ~1 s without touching data and the
  first window comes forward (also when minimised); the self-tests still pass while a normal
  instance runs; `cargo tree` shows exactly one new package; clippy/tests/fmt pass; capabilities
  unchanged.
- **Verify:** headless where possible: start a normal instance hidden via the self-test is not
  enough (self-test skips the plugin), so add a Rust test around the callback's focus function
  and ask the **owner** to double-launch once. Check `Get-CimInstance Win32_Process -Filter
  "Name='observatory-app.exe'"` shows one process and one `nvidia-smi.exe`.

### R2. Make upgrades data-safe (fixes F2, F14; part of F3)

Use `installerHooks` plus a custom English language file, not a full template:

1. `customLanguageFiles: { "English": "nsis/English.nsh" }` (copy of the bundler's English file)
   with clearer strings: `deleteAppData` = "Also delete my chats, uploads, skills, settings and
   logs (cannot be undone)"; upgrade text recommending "Do not uninstall" for upgrades.
2. A hook (`NSIS_HOOK_PREUNINSTALL`) that, when `$DeleteAppDataCheckboxState = 1`, refuses to
   delete if either data folder is, or contains, a reparse point (walk with `FindFirst`/
   `GetFileAttributesW & 0x400`), clearing `$DeleteAppDataCheckboxState` and telling the user
   which link it found. This runs before the template's `RmDir /r` in the same section (F3).
3. Owner decision: make upgrades skip the uninstall step. The bundler has no switch for the
   default radio; options are (a) leave the default and rely on the clearer text, (b) a custom
   template that defaults to "Do not uninstall" on upgrade, or (c) always ship upgrades as
   `/UPDATE`-style (only possible through the updater plugin or a documented command line).

- **Effort:** small for 1-2 (a day including a VM test), medium for 3b.
- **Dependencies:** none (NSIS only). Must land **before the first build given to anyone**, since
  the installed uninstaller governs later upgrades.
- **Risks:** hooks use NSIS variables defined by the template (`$DeleteAppDataCheckboxState`);
  a bundler upgrade could rename them. Pin the CLI (R8).
- **Acceptance:** upgrade path shows the new text; with a junction under `chats` pointing at a
  scratch folder, ticking the box deletes nothing outside `%APPDATA%\com.zead.observatory` and
  explains why; without links, behaviour is unchanged.
- **Verify:** only in a throwaway Windows VM or Windows Sandbox (never on the owner's desktop),
  install 0.0.1, create test chats, install 0.0.2, exercise both radio choices and the box with
  and without a junction. Agents may read the generated `installer.nsi` to confirm the hook is
  included.

### R3. Install to `%LOCALAPPDATA%\Programs\Observatory` (fixes F6), if the owner wants it

Two workable ways with tauri-bundler 2.11:

- **(a) Hook trick, GUI installs only:** in the same hooks file,
  `!define MUI_CUSTOMFUNCTION_GUIINIT ObsDefaultDir` and a function that, when `$INSTDIR` equals
  `$LOCALAPPDATA\Observatory` and `HKCU\Software\zead\Observatory` has no value, sets
  `$INSTDIR` to `$LOCALAPPDATA\Programs\Observatory`. Silent `/S` installs keep the old default.
- **(b) Custom template:** copy `tauri-bundler-2.11.0/src/bundle/windows/nsis/installer.nsi`,
  change line 351, set `bundle.windows.nsis.template`. Covers silent installs, but must be
  re-diffed against every bundler upgrade.

Recommendation: (a) now if wanted, because it is one small file and degrades to today's
behaviour. Existing installs keep their folder (previous-location key), which is the right
default; moving an existing install means uninstall then install.

- **Effort:** small. **Risks:** relies on MUI2 internals (`MUI_CUSTOMFUNCTION_GUIINIT`), stable
  for many NSIS releases. **Acceptance:** fresh GUI install proposes
  `%LOCALAPPDATA%\Programs\Observatory`; an existing install keeps its folder; `/D=` still wins.
  **Verify:** generated `installer.nsi` contains the hook; install test in a VM/Sandbox only.

### R4. Graceful exit: save the partial reply (fixes F4, F10)

Handle `RunEvent::ExitRequested` (and the window's `CloseRequested`): call a new
`ChatService::stop_all()` that cancels every running turn and waits (bounded, e.g. 3 s) until
the running-turn map is empty, so each turn saves its partial text with `stopped: true` exactly
as Stop does today; then let the exit continue. Log "shutdown: stopped N replies". Also correct
the two doc comments in `telemetry/bridge.rs` to say the Job Object is what ends nvidia-smi.

- **Effort:** small to medium. **Dependencies:** none. **Risks:** the wait must never hang the
  exit (hard timeout); a save failing at exit is logged, not shown.
- **Acceptance:** closing during a streamed reply leaves the chat file with the partial assistant
  message and `stopped: true`; exit takes under 3 s even when Ollama stalls; no
  `nvidia-smi.exe` remains.
- **Verify:** unit test with the fake Ollama (start a turn, call `stop_all`, assert the saved
  message); extend the chat self-test to exit mid-stream and check the file.

### R5. Crash and start-up visibility (fixes F5, part of F8)

- Open the logger before anything that can fail, falling back to `%TEMP%` if the data dir
  cannot be created, and install the panic hook first in `main()`.
- On a setup error show one native message box (`rfd` is not needed: Tauri's own dialog is a
  plugin; `MessageBoxW` from `windows-sys` with `Win32_UI_WindowsAndMessaging` is a feature, not
  a crate) naming the log path, then exit non-zero.
- At start, sweep `*.json.<8 hex>.tmp` files older than one hour in `chats/` and `uploads/`
  and `settings.json.*.tmp`, logging the count (never names). Show the count in Usage if any.
- Optional: log a "previous run did not shut down cleanly" line by writing a small
  `running` marker at start and removing it in the exit handler.

- **Effort:** small. **Risks:** the sweep must only match the exact temp pattern.
- **Acceptance:** a forced setup error (test hook) produces a log line and a visible message; a
  planted stale temp file is removed at next start and counted in the log; fresh temp files are
  left alone. **Verify:** Rust tests for the sweep and the pattern; self-test still exits 0.

### R6. Durability of atomic writes (fixes F9)

Call `File::sync_all()` on the temp file before the rename in `write_atomic`. Content stays
byte-identical to LOCAL. Cost: a few ms per save on SSD.

- **Effort:** tiny. **Acceptance:** all existing store tests pass; byte-identical output tests
  unchanged. **Verify:** `cargo test -p observatory-chats`.

### R7. WebView2 offline option (F7), owner decision

| Mode | Added size | Needs internet at install | Notes |
|---|---|---|---|
| `downloadBootstrapper` (today) | 0 | yes, only if WebView2 missing | Tiny installer, fails offline |
| `embedBootstrapper` | ~1.8 MB | yes | Saves a download, still online |
| `offlineInstaller` | ~127 MB | no | Evergreen runtime, auto-updated by Windows afterwards |
| `fixedRuntime` | ~180 MB | no | Pinned runtime shipped with the app; **we** must ship WebView2 security updates; not recommended |
| `skip` | 0 | no | App fails to start without WebView2 |

Recommendation: keep `downloadBootstrapper` for the owner's own machine (Windows 11 always has
WebView2, so no download happens). If an offline machine is ever a target, build a second
"offline" installer with `offlineInstaller`. The bundler downloads that file once at build time
into `%LOCALAPPDATA%\tauri`, so the first such build is online. Set
`bundle.windows.minimumWebview2Version` only if a WebView2 feature becomes required.

### R8. Versions, releases and checksums (fixes F12, F13)

- Add `[workspace.package] version = "0.0.1"` (plus edition, license, authors) to the root
  `Cargo.toml`, `version.workspace = true` in every crate, and **remove `version` from
  `tauri.conf.json`** so Tauri falls back to the app crate's Cargo version (documented in
  tauri-utils 2.11). One place to bump; installer and About show the same number. Add a test
  that `tauri.conf.json` has no `version` key (or that it equals `CARGO_PKG_VERSION`).
- A release checklist in `docs/RELEASING.md` (owner-approved doc): bump version, update
  `THIRD-PARTY-NOTICES.md`, build with the pinned CLI, run the gates and both self-tests,
  `Get-FileHash -Algorithm SHA256` into `SHA256SUMS.txt`, release notes in
  `docs/releases/vX.Y.Z.md`, tag `vX.Y.Z` (separate from `milestone/*` tags).
- Pin the CLI by recording its version in the checklist and checking
  `cargo tauri --version` before a release build (installing a specific version is the owner's
  call, since it is a global install).

- **Effort:** small. **Acceptance:** one version string in the repo (besides the lockfile and
  docs); the generated `installer.nsi` shows `!define VERSION` equal to the Cargo version;
  `app_info` reports the same. **Verify:** `cargo metadata --offline --no-deps` versions;
  read the generated script.

### R9. Signed updates and code signing: prepare only (F11)

Do now (costs nothing):
- Keep the identifier `com.zead.observatory` and the product name stable forever (data path,
  mutex name, uninstall key and AppUserModelID all derive from them).
- Keep semver versions; the NSIS version compare and the updater both rely on it.
- Publish `SHA256SUMS.txt` with every installer (R8).

Later, only if the app is distributed beyond this PC:
- **Code signing:** an OV certificate from a CA (available to individuals; SmartScreen
  reputation still builds over time, EV no longer skips it) via `certificateThumbprint`,
  `digestAlgorithm: "sha256"`, `timestampUrl`, or **Azure Artifact Signing** (formerly Trusted
  Signing, about $9.99/month, via `signCommand` and `artifact-signing-cli`). Microsoft's docs
  limit **individual** Public Trust signing to the USA and Canada, and a Q&A answer suggests
  individual onboarding may be paused, so check eligibility first. Also sign the uninstaller
  (the bundler does this when signing is configured).
- **Updater:** `tauri-plugin-updater` needs a minisign key pair (`cargo tauri signer generate`),
  `createUpdaterArtifacts: true`, the public key in config and HTTPS `endpoints` (a static JSON
  file works). Losing the private key means installed copies can never update. It adds an HTTP
  client stack (many new crates) and makes the app contact the internet, which conflicts with
  VISION principle 1 and the localhost-only rule. Recommendation: no updater; manual versioned
  installers with checksums. If ever wanted, make it a manual "Check for updates" button, off by
  default, shown in the transparency log.

### R10. Tray, start with Windows, background operation (optional)

- **Crates:** Tauri's `tray-icon` feature uses `tray-icon 0.27.0` and `muda 0.22.2`, both
  already locked and cached (no new crates). Autostart: `tauri-plugin-autostart` brings new
  crates (`auto-launch` and friends); writing the `HKCU\...\Run` value `Observatory` directly
  with `windows-sys` (registry feature) needs none, and the uninstaller already removes that
  exact value name.
- **Value:** low today. The app's job (chat, Monitor) is in the window; there is no background
  task (no saved history, no alerts) that would benefit. It becomes worth it with saved history
  or alerts (ROADMAP M5/M7).
- **Risks:** an invisible app still costs ~224 MiB and ~7 % of one core plus nvidia-smi;
  "close" no longer means exit (surprising, and conflicts with the installer's force-kill and
  with R4); tray menus are new UI to keep accessible; autostart contradicts "nothing happens
  behind the owner's back" unless clearly shown.
- **Recommendation:** not now. If added later: off by default, a Settings › General toggle with
  default and reset, single instance (R1) is a prerequisite, and telemetry pauses while hidden.

---

## 4. Decisions the owner must make

1. **Single instance:** approve `tauri-plugin-single-instance` 2.5.5 (one new crate, Apache-2.0
   OR MIT, one online `cargo fetch`) or prefer the hand-rolled mutex (no new crate, more unsafe
   code, weaker window focus).
2. **Upgrade flow:** keep "Uninstall before installing" as the default on upgrade (with clearer
   wording), or carry a custom template that defaults to "Do not uninstall".
3. **Install folder:** move new installs to `%LOCALAPPDATA%\Programs\Observatory` (hook, GUI
   only) or keep `%LOCALAPPDATA%\Observatory`.
4. **WebView2:** stay online-bootstrapper only, or also build an offline (~127 MB) installer.
5. **Delete-app-data box:** keep it (with the link guard and clearer text), or remove it and
   tell users to delete the folder themselves.
6. **Release practice:** adopt `vX.Y.Z` tags, release notes and `SHA256SUMS.txt`; whether to pin
   and record the `cargo-tauri` version.
7. **Signing and updater:** confirm "no updater, unsigned for personal use" for now; revisit only
   if the app is shared.
8. **Tray and autostart:** confirm "not now".

---

## 5. Sources

Local (read):
- `app/src-tauri/tauri.conf.json`, `app/src-tauri/Cargo.toml`, `Cargo.toml`, crate manifests
- `target/release/nsis/x64/installer.nsi`, `pages/reinstall.nsh`, `pages/uninstall-confirm.nsh`,
  `process.nsh`, `webview2.nsh`, `shortcuts.nsh`, `English.nsh`
- `~/.cargo/registry/src/.../tauri-bundler-2.11.0/src/bundle/windows/nsis/{mod.rs,installer.nsi}`
- `~/.cargo/registry/src/.../tauri-utils-2.11.0/src/config.rs` (`NsisConfig`, `WindowsConfig`,
  `WebviewInstallMode`, app `version`)
- `~/.cargo/registry/src/.../tauri-2.13.0/src/app.rs` (`run`, `cleanup_before_exit`)
- `%LOCALAPPDATA%\tauri\NSIS-3.13\Contrib\Modern UI 2\Interface.nsh:291-300`
- `app/src-tauri/src/{main.rs,applog.rs,telemetry/bridge.rs,chat/service/{mod.rs,turn.rs},skills/store.rs}`,
  `crates/observatory-core/src/{child.rs,gpu.rs}`,
  `crates/observatory-chats/src/{store.rs,settings.rs}`

Web:
- Tauri v2 Windows installer: https://v2.tauri.app/distribute/windows-installer/
- Tauri v2 single-instance plugin: https://v2.tauri.app/plugin/single-instance/
- Plugin Windows source: https://raw.githubusercontent.com/tauri-apps/plugins-workspace/v2/plugins/single-instance/src/platform_impl/windows.rs
- crates.io versions and licence: https://crates.io/api/v1/crates/tauri-plugin-single-instance
- crates.io dependencies: https://crates.io/api/v1/crates/tauri-plugin-single-instance/2.5.5/dependencies
- RustSec (no package page, 404): https://rustsec.org/packages/tauri-plugin-single-instance.html
- OSV search: https://osv.dev/list?q=tauri-plugin-single-instance&ecosystem=crates.io
- Tauri v2 updater plugin: https://v2.tauri.app/plugin/updater/
- Tauri v2 Windows code signing: https://v2.tauri.app/distribute/sign/windows/
- Azure Artifact Signing pricing: https://azure.microsoft.com/en-us/pricing/details/artifact-signing/
- Artifact Signing quickstart (individual eligibility): https://learn.microsoft.com/azure/artifact-signing/quickstart
- Microsoft code signing options: https://learn.microsoft.com/windows/apps/package-and-deploy/code-signing-options
- Q&A on individual onboarding: https://learn.microsoft.com/en-us/answers/questions/5810735/cant-create-a-new-trusted-signing-individual-ident
- NSIS RMDir reference: https://nsis.sourceforge.io/Reference/RMDir
- NSIS `myDelete` source: https://raw.githubusercontent.com/kichik/nsis/master/Source/exehead/util.c
- Tauri issue on per-user default dir: https://github.com/tauri-apps/tauri/issues/6928
