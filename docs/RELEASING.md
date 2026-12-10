# Releasing Observatory

How a version of Observatory is built, checked and published (decision D7: manual, versioned
releases with SHA-256 checksums, release notes, a dependency inventory and documented build
steps; unsigned, for private use only). Nothing here is automatic: the owner decides when a
release happens, and only the owner pushes tags.

## 1. Prerequisites

| Tool | Version | Check with |
|---|---|---|
| Windows 11 x64 | | |
| Rust (rustc, cargo, rustfmt, clippy) | **1.100.1** | `rustc --version` |
| Node.js (UI tests only) | 24 | `node --version` |
| Tauri CLI | **2.13.0** (bundles tauri-bundler 2.11.0) | `cargo tauri --version` prints `tauri-cli 2.13.0` |
| NSIS and the Tauri NSIS plugin | 3.13 and nsis_tauri_utils 0.6.1 | `%LOCALAPPDATA%\tauri\NSIS-3.13`; the bundler downloads them on its first run |
| WebView2 bootstrapper | Microsoft's current one | `%LOCALAPPDATA%\tauri\MicrosoftEdgeWebview2Setup.exe`; the bundler downloads it on its first run (section 9) |

Versions recorded on 2026-12-09. The Tauri CLI is a global install (`~/.cargo/bin`), not pinned
by the repository. A different CLI can produce a different installer and can break the
installer hooks (section 8), so check `cargo tauri --version` before every release build.
Installing a specific version is the owner's call:
`cargo install tauri-cli --version 2.13.0 --locked` (needs the network).

**Toolchain pin.** CI installs exactly rustc 1.100.1 (`RUSTUP_TOOLCHAIN` in
`.github/workflows/ci.yml`), and `scripts/check.ps1` warns when the local rustc differs. There is
deliberately no `rust-toolchain.toml` yet: rustup treats `1.100.1` as a toolchain separate from the
installed `stable` (which is 1.100.1 today), so the file would make every local cargo command
either fail ("toolchain is not installed") or download about 300 MB, which breaks the offline
gate. To adopt it, the owner runs once
`rustup toolchain install 1.100.1 --profile minimal --component rustfmt,clippy`, then adds:

```toml
# rust-toolchain.toml
[toolchain]
channel = "1.100.1"
components = ["rustfmt", "clippy"]
profile = "minimal"
```

## 2. The version

The version is written in one place: `[workspace.package] version` in the root `Cargo.toml`.
Every crate has `version.workspace = true`, and `tauri.conf.json` has no `version`, so Tauri
uses `observatory-app`'s version for the installer, the exe and Add/Remove Programs, and the app
shows the same number. `app/src-tauri/src/release_tests.rs` fails if a version comes back into
`tauri.conf.json` with a different value or any workspace member (read from the root
`Cargo.toml`'s `members`) stops inheriting it. Since S7a the root `Cargo.toml` is a virtual
workspace with no crate of its own (the egui crate was retired), so cargo commands that build
the app need `-p observatory-app`.

To bump: edit that one line, then `cargo update --workspace --offline` (updates only the
workspace's own entries in `Cargo.lock`), and commit both files. Also update the title of
`README.md` and `app/preview/mock.js` if they show the version.

## 3. The gate

Run the whole local gate from the repository root:

```
powershell -ExecutionPolicy Bypass -File scripts\check.ps1
```

It stops at the first failure and runs, offline: toolchain check, `cargo fmt --check`, clippy with
`-D warnings`, `cargo test --workspace --locked --offline`, `node --test "app/ui/tests/*.test.js"`,
the release build, both headless self-tests (plain and chat; `-NoSelfTests` skips them), the
third-party files check and the uninstaller's data-safety test. CI runs the same steps except the
self-tests and the data-safety test (they need this machine's WebView2 and NSIS).

Never release with a failing step. Record the test counts in the release notes.

## 4. Build the installer

```
cd app\src-tauri
cargo tauri build --bundles nsis -- --locked --offline
```

Output: `target\release\bundle\nsis\Observatory_<version>_x64-setup.exe` (about 6.2 MiB, of which
1.9 MB is Microsoft's WebView2 bootstrapper). The first build on a PC needs internet once to fetch
that bootstrapper (section 9); after that, builds are offline.

The page is embedded from `app/src-tauri/gen/ui`, a plain copy of `app/ui` without
`app/ui/tests` that `app/src-tauri/build.rs` refreshes on every build (also for a plain
`cargo build`). `tauri.conf.json`'s `beforeBuildCommand` only creates the empty folder so the CLI's
"web assets exist" check passes on a fresh clone. `gen/` is ignored by git.

Then check what was built, without running it:

```
powershell -ExecutionPolicy Bypass -File scripts\check-installer.ps1
powershell -ExecutionPolicy Bypass -File scripts\test-installer-safety.ps1
```

`check-installer.ps1` reads the generated `target\release\nsis\x64\installer.nsi`: version,
hook positions, the guarded `RmDir /r`, WebView2 mode and repair-section order, the embedded
bootstrapper's Microsoft signature, install folder logic, shipped licence files, our English
strings against the bundler's, and a recompile with warnings as errors. It prints the
installer's size and SHA-256, and the bootstrapper's.

## 5. Checksums

```
powershell -ExecutionPolicy Bypass -File scripts\checksums.ps1
```

writes `SHA256SUMS.txt` next to the installer (`<sha256>  <file name>`). Anyone can verify a copy
with `(Get-FileHash .\Observatory_<version>_x64-setup.exe -Algorithm SHA256).Hash`.

## 6. Dependency inventory and licence texts

```
powershell -ExecutionPolicy Bypass -File scripts\update-third-party.ps1
```

regenerates `THIRD-PARTY-NOTICES.md` (crate, version, licence, source; plus pdf.js, KaTeX and Prism) and
`THIRD-PARTY-LICENSES.txt` (every distinct licence text once, the crates under it with their
copyright lines, crates without a licence file, pdf.js's two LICENSE files, and KaTeX's and Prism's), offline, from
`cargo metadata --filter-platform x86_64-pc-windows-msvc` and the crate sources in the cargo
registry. Both files ship in the installer. It writes the same two lists for Linux
(`--filter-platform x86_64-unknown-linux-gnu`) as `THIRD-PARTY-NOTICES-linux.md` and
`THIRD-PARTY-LICENSES-linux.txt`, which the Linux packages ship under the usual names
(`tauri.linux.conf.json`). `-Target windows|linux` limits it to one. `-Check` only reports
whether they are current; the gate and both CI jobs run it, so a dependency change without
regenerated files fails. The vendored web libraries live in `app/ui/vendor/`; KaTeX's and
Prism's `SOURCE.txt` record the tarball integrity, the advisories checked and each file's
SHA-256 (a node test checks them). Updating one means re-vendoring, rewriting `SOURCE.txt`
and running this script.

The AppImage also carries system libraries (GTK, WebKitGTK and others, several LGPL).
`THIRD-PARTY-SYSTEM-LIBRARIES-linux.md` lists their Ubuntu 22.04 source packages, licences and
where to get the source; it ships inside both Linux packages. CI's Linux job checks it against
the AppImage it built (`scripts/linux-system-libraries.py`) and fails when a library is added or
gone; the log then shows the new text: copy it into the file (and add a licence to the script's
table for a new source package). The job also writes the exact versions to
`system-libraries-linux.txt` in its artifact, which the release publishes.

## 7. Release notes, tag, publish

1. Write `docs/releases/vX.Y.Z.md`:

   ```markdown
   # Observatory X.Y.Z (YYYY-MM-DD)

   Installer: Observatory_X.Y.Z_x64-setup.exe, SHA-256 <hash>, <size> bytes. Unsigned.
   Built with rustc <version>, tauri-cli <version>, from commit <hash>.

   ## What changed
   ## Known issues
   ## Checks
   Gate: <n> Rust tests, <n> UI tests, self-tests ok, data-safety test <n> passed.
   Sandbox checklist (tools/sandbox/CHECKLIST.md): <PASS/FAIL per section, or NOT TESTED>.
   ## Dependencies
   <crates added, removed or updated; THIRD-PARTY-NOTICES.md regenerated>
   ```

2. Commit the notes, the version bump and the regenerated third-party files.
3. Tag the release commit: `git tag -a vX.Y.Z -m "Observatory X.Y.Z"`. Release tags are `v*`;
   `milestone/*` tags stay for review stages.
4. Keep the installer and `SHA256SUMS.txt` together. Pushing the tag or publishing the files
   happens only when the owner says so.

## 8. Installer design (read before changing `app/src-tauri/nsis/`)

The installer is Tauri's stock NSIS template (tauri-bundler 2.11.0) with supported options only:
`installerHooks` (`nsis/hooks.nsh`) and `customLanguageFiles` (`nsis/English.nsh`). There is no
custom template.

**Upgrades never delete data.** On an upgrade, downgrade or reinstall, the stock installer
offers "Uninstall before installing" (selected by default) and then runs the *installed*
version's `uninstall.exe` with `_?=<install folder>`. Stock uninstallers then show their
confirmation page with the "delete the application data" box. Observatory's uninstaller
recognises that case (`un.ObsIsInPlaceUninstall`). Without `_?=`, NSIS always copies the
uninstaller to `%TEMP%\~nsuN.tmp\` and runs the copy, so a normal uninstall is exactly "running
from a `~nsu*.tmp` folder directly inside `%TEMP%`". Anything else counts as in place: the
program folder (`$EXEDIR`) equal to `$INSTDIR` after both are made full, long (no 8.3 names),
without a trailing backslash and compared ignoring case, or equal after following junctions, and
also any location the uninstaller does not recognise, so an unclear case keeps the data rather
than offering to delete it. (`_?=` itself cannot be read: NSIS removes it from `$CMDLINE` before
the uninstaller's code runs.) It then behaves like Tauri's update mode (`/UPDATE`): no confirmation
page, no box, data, shortcuts and the autostart value kept, window closes by itself. The "app is
running" question still appears. Because the uninstaller that runs is the one already installed,
this protects upgrades *from* the first build that carries it; nothing was installed before.

**The delete box (D5).** Unticked unless `/DELETEAPPDATA`. Its text is "Also delete my chats and
settings (cannot be undone)". The hook takes the user's choice and clears the template's own
flag, so the template's unguarded `RmDir /r` never runs; the hook then deletes
`%APPDATA%\com.zead.observatory` and `%LOCALAPPDATA%\com.zead.observatory` through
`ObsRemoveDataFolder` (`nsis/data-safety.nsh`). It refuses, deletes nothing and tells the user which
folder to remove by hand when the path is not a plain absolute drive path in canonical form, does
not end in `com.zead.observatory`, is a file, or when the folder or anything inside it is a
reparse point (junction, symbolic link, mount point, cloud placeholder) or cannot be inspected
(access error, path longer than the classic limit, a folder that cannot be listed, or any listing
error other than "no more files"). Proved headlessly by `scripts/test-installer-safety.ps1`
(temporary folders only, real junctions; symbolic links are tested when the user may create them;
a listing error is forced in a test-only build).

When the box is ticked, the uninstaller also removes Observatory's registry keys
(`HKCU\Software\zead\Observatory`, which holds the install location and the installer language).
It does that **even when the guard refuses a data folder**: the keys hold no user data and only
help a later install find the old folder, so keeping them would not protect anything. The refused
folder stays exactly as it was and the uninstaller names it.

**Install folder (D4): kept at `%LOCALAPPDATA%\Observatory`.** `%LOCALAPPDATA%\Programs\Observatory`
was tried on paper and rejected because it cannot be made reliable for all three modes with
supported options. The template sets `$INSTDIR` in `.onInit`, which hooks cannot touch:
`/D=` wins, then the recorded previous location (`HKCU\Software\zead\Observatory`), else
`$LOCALAPPDATA\Observatory`. A hook could change the default for windowed installs (MUI's GUI init
runs after `.onInit`), but silent `/S` installs have no GUI init, and the only other early hook
point would need template variables before the template declares them. Two mechanisms for one
default, neither testable without running the installer, is the kind of workaround D4 rules out;
a custom template would work but must be re-synced with every bundler release. Existing installs
keep their recorded folder either way.

**What depends on the template.** `hooks.nsh` uses the template variables `$PassiveMode`,
`$UpdateMode` and `$DeleteAppDataCheckboxState`, the defines `BUNDLEID`, `PRODUCTNAME`,
`MANUKEY`, `MANUPRODUCTKEY`, `TAURIDIR`, and the hook positions (hooks included before the
variables; `NSIS_HOOK_PREFINISHPAGE` at top level before `MUI_LANGUAGE`; `NSIS_HOOK_PREUNINSTALL`
first in the uninstall section; `NSIS_HOOK_POSTUNINSTALL` after the template's delete block). The
build fails (`!pragma warning error 6000/6001`, `!error`) if a variable or define disappears or the
finish-page hook moves; `check-installer.ps1` checks the rest. **After any Tauri CLI upgrade:** run
`check-installer.ps1` and `test-installer-safety.ps1`, re-copy the bundler's
`languages/English.nsh` into `nsis/English.nsh` (changing the same two strings), and read the
template's uninstall section and `pages/reinstall.nsh` for changes to the `_?=` call.

Other installer facts: per-user (`currentUser`), no admin rights; publisher zead; Start menu
shortcut always, desktop shortcut from the finish page or always in `/S` and `/P` mode (`/NS`
suppresses both); downgrades allowed; unsigned.

## 9. WebView2 (D6)

`webviewInstallMode` is `embedBootstrapper` (lead decision in the S4 review). Microsoft's small
WebView2 bootstrapper is shipped inside the installer (about 1.9 MB) and runs only when the
runtime is missing. The stock `downloadBootstrapper` mode was dropped because it downloads with
NSIS's `NSISdl` plugin, which only speaks plain HTTP (it drops the `https://` of Microsoft's
link and connects to port 80; NSIS source `Contrib/NSISdl/httpget.cpp`), then runs the file
without checking a signature.

**The one network access of a build.** The first `cargo tauri build` on a PC fetches the
bootstrapper once, over HTTPS, from Microsoft's link
`https://go.microsoft.com/fwlink/p/?LinkId=2124703`, and keeps it as
`%LOCALAPPDATA%\tauri\MicrosoftEdgeWebview2Setup.exe`; later builds reuse that file and are fully
offline (cargo itself always runs `--offline`). The bundler does not check the file, so
`scripts/check-installer.ps1` does: it fails unless the file embedded in the build has a valid
Authenticode signature from "CN=Microsoft Corporation", and prints its SHA-256. Microsoft
updates the bootstrapper from time to time, so the hash changes and the signature is what is
checked. The file fetched in S4 (2026-12-09):

| | |
|---|---|
| Source | `https://go.microsoft.com/fwlink/p/?LinkId=2124703` |
| SHA-256 | `73A3C800E8F46029116BEBD78E617A8036510FADB4D09F0285535B6B009EBCAC` |
| Size, version | 1,994,464 bytes, 1.3.327.23 |
| Signer | CN=Microsoft Corporation (issuer Microsoft Code Signing PCA 2024), time-stamped |

Record the new hash in the release notes when it changes. To fetch a fresh copy, delete the
cached file and build again.

**When it runs.** The installer reads the runtime's version (`pv`) from
`HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`,
then the same key under HKCU. Only when both are empty does the stock section run the bootstrapper
with `/silent /install`; a failure stops the installer with "Failed to install WebView2! The app
can't run without it." Windows 11 always has the runtime, so on the owner's PC it never runs.
Updates (`/UPDATE`) never install WebView2.

**A broken runtime is repaired (hook).** The stock check counts any non-empty `pv` as installed,
but Microsoft's guidance treats `0.0.0.0` (left by a failed or partly removed runtime) as missing.
`hooks.nsh` declares a hidden section, `-ObsWebView2Repair`, at `NSIS_HOOK_PREFINISHPAGE`, which
the template expands above its `!include "webview2.nsh"`, so it runs first. It runs the same
embedded bootstrapper when the stock check would say "installed" but neither value is a real
version (`webview2-repair.nsh`), and stops the installer if that fails. When no value exists at
all it does nothing and the stock section installs as usual. `check-installer.ps1` checks the
section order; the decision is tested against a temporary HKCU key in
`test-installer-safety.ps1`. Running the bootstrapper itself is **not tested** (it needs a PC
without a working runtime, and network).
**Offline installer, later.** To build a variant that needs no internet on a PC without WebView2
(about 127 MB bigger), without changing `tauri.conf.json`:

```
cd app\src-tauri
cargo tauri build --bundles nsis --config "{\"bundle\":{\"windows\":{\"webviewInstallMode\":{\"type\":\"offlineInstaller\",\"silent\":true}}}}" -- --locked --offline
```

The first such build downloads Microsoft's offline runtime installer into `%LOCALAPPDATA%\tauri`
(so it is online once); check its signature as above before shipping it. The repair hook supports
this mode too (it then runs the offline installer). Not built or tested in S4. Rename the result (for example `Observatory_X.Y.Z_x64-offline-setup.exe`)
before building the normal one, which uses the same file name, and give it its own line in
`SHA256SUMS.txt`. `checksums.ps1` writes a one-line file and replaces any existing one, so hash
the renamed file separately (`scripts\checksums.ps1 -Installer <renamed exe> -OutFile <scratch>\offline.txt`)
and add that line to `SHA256SUMS.txt` after running `checksums.ps1` for the normal installer.

## 10. Test build for the upgrade steps of the Sandbox checklist

```
# in a clean working tree
(edit [workspace.package] version in Cargo.toml to the next patch, e.g. 0.0.2)
cargo update --workspace --offline
cd app\src-tauri; cargo tauri build --bundles nsis -- --locked --offline; cd ..\..
copy target\release\bundle\nsis\Observatory_0.0.2_x64-setup.exe <somewhere outside target>
git checkout -- Cargo.toml Cargo.lock
(rebuild the real version, then)
powershell -File tools\sandbox\prepare-kit.ps1 -UpgradeInstaller <that copy>
```

Never tag or publish a test build.

## 11. Before wider distribution (prepare only; nothing is set up)

Today's builds are unsigned and for the owner's own PC. Before anyone else gets a copy:

**Authenticode signing.** Unsigned downloads trigger SmartScreen ("Windows protected your PC"),
and Smart App Control can block them. Options: an OV code-signing certificate from a CA
(`bundle.windows.certificateThumbprint`, `digestAlgorithm: "sha256"`, `timestampUrl`), or Azure
Artifact Signing through `bundle.windows.signCommand` (check eligibility for individuals first).
With signing configured the bundler also signs the uninstaller and the NSIS plugins. Keep the
identifier `com.zead.observatory` and the product name unchanged forever: the data folder,
single-instance mutex, uninstall key and shortcut identity all derive from them.

**Signed updates.** Built in S8b: see section 13.

## 12. CI

`.github/workflows/ci.yml` runs two jobs for every push and pull request, with a read-only
token (`permissions: contents: read`) and no secrets. Tests that need the real Ollama stay
`#[ignore]`d.

- **Windows** (`windows-latest`): checkout, rustc 1.100.1 with rustfmt and clippy, Node 24, a
  cargo cache keyed on `Cargo.lock`, `cargo fetch --locked`, fmt, clippy `-D warnings`,
  `cargo test --workspace --locked`, the UI tests, a release build of `observatory-app` and
  `update-third-party.ps1 -Check`. Nothing uploaded.
- **Linux** (S9, `ubuntu-22.04`): the Tauri system packages (WebKitGTK 4.1, GTK 3, librsvg,
  libxdo, OpenSSL, patchelf, file, xvfb), the same toolchain, fmt, clippy `-D warnings`,
  `cargo test --workspace --locked`, `cargo tauri build --bundles deb,appimage -- --locked` with
  tauri-cli 2.13.0 (installed `--locked`, cached), both self-tests under `xvfb-run`
  (`scripts/linux-selftest.sh`), then `SHA256SUMS-linux.txt`. It uploads the `.deb`, the
  `.AppImage` and the checksums as the workflow artifact `observatory-linux-x86_64` (kept 14
  days). Each check runs even when an earlier one failed, so one run reports every failure.

Third-party actions are pinned to full commit SHAs (looked up 2026-12-09):

| Action | Tag | Commit |
|---|---|---|
| actions/checkout | v7.0.1 | `3d3c42e5aac5ba805825da76410c181273ba90b1` |
| actions/setup-node | v7.1.0 | `949feb2413d6458794dcd2491c4babbbce0c15c1` |
| actions/cache | v6.1.0 | `55cc8345863c7cc4c66a329aec7e433d2d1c52a9` |
| actions/upload-artifact | v7.0.2 | `cf430e030ddbb5b0abf93d22962f4752f3646cd9` |

To update one, look up the new tag's commit (`https://api.github.com/repos/<owner>/<repo>/commits/<tag>`),
prefer a release at least two weeks old, and change the SHA and the comment together.

## 13. Signed updates (S8b)

Observatory checks `https://github.com/Zeadows/Observatory-releases/releases/latest/download/latest.json`
(`app/src-tauri/src/updates/mod.rs` `ENDPOINT`) and installs only an installer whose minisign
signature matches the public key in `tauri.conf.json` (`plugins.updater.pubkey`, key ID
`FED2AEFFE05C5DF1`). The private key is the owner's alone: agents never read, copy or print it.
**Losing it means installed copies can never update again** (they would need a manual install
of a build with a new key). Keep a backup of the key file and its password somewhere safe.

The page never talks to the plugin (no `updater:*` permission); Observatory's own `updates_*`
commands do, from Rust.

### What the owner does at release time

1. Do sections 2 (version), 3 (gate) and 7.1 (release notes `docs/releases/vX.Y.Z.md`, with a
   `## What changed` section: its text becomes the notes shown in the app before installing).
2. In a new PowerShell window, for this one build only:

   ```
   $env:TAURI_SIGNING_PRIVATE_KEY_PATH = "$env:USERPROFILE\.tauri\observatory-updater.key"
   $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = '<the key password>'
   powershell -ExecutionPolicy Bypass -File scripts\publish-release.ps1 -Build
   ```

   It builds with `--config app\src-tauri\tauri.updater.conf.json` (the release-only overlay that
   turns on `bundle.createUpdaterArtifacts`; the normal config leaves it off so every keyless
   build and the gate keep working), passes the key path to the Tauri CLI as
   `TAURI_SIGNING_PRIVATE_KEY`, runs `scripts\check-installer.ps1` and `scripts\checksums.ps1`,
   and writes `latest.json` next to the installer. It prints the `gh release create` command it
   would run. Nothing is sent. Close the window afterwards (the password was only in it).
3. Check the output: `target\release\bundle\nsis\` holds `Observatory_X.Y.Z_x64-setup.exe`, its
   `.sig`, `SHA256SUMS.txt` and `latest.json` (version, notes, `pub_date`, and
   `platforms.windows-x86_64` with the signature and the release URL).
4. Install it over the current version on a test PC (or the Sandbox) once by hand.
5. Publish (needs `gh auth login` once, with rights on `Zeadows/Observatory-releases`; the repo
   needs at least one commit so a tag can be made):

   ```
   powershell -ExecutionPolicy Bypass -File scripts\publish-release.ps1 -Publish
   ```

   This runs `gh release create vX.Y.Z --repo Zeadows/Observatory-releases --title "Observatory
   X.Y.Z" --notes-file docs\releases\vX.Y.Z.md` with the installer, `.sig`, `latest.json` and
   `SHA256SUMS.txt`. GitHub marks it as the latest release, which is what
   `/releases/latest/download/latest.json` points at, so every copy with checks on sees it at its
   next start. Agents never run `-Publish`.
6. Tag the source commit as in section 7.

`scripts\test-publish-release.ps1` (part of the gate) tests the dry run with a stand-in
installer and the test signature: `latest.json`, `SHA256SUMS.txt`, every refusal, and that the
script only checks and passes on the key variables.

### How an update installs (NSIS update mode)

"Restart and update" (only after a download whose signature matched):

1. Observatory runs its orderly shutdown (`orderly_shutdown` in `main.rs`: sampler, chats,
   Local AI per "Stop local AI when Observatory closes") through the plugin's `on_before_exit`.
2. The plugin writes the installer to a temporary file and starts it with
   `/P /R /UPDATE` (`plugins.updater.windows.installMode: "passive"`: a progress window, no
   questions), then Observatory exits.
3. In `/UPDATE` mode tauri-bundler 2.11.0's template skips the "reinstall" page and does **not**
   run the old uninstaller, so our uninstall hooks (`nsis/hooks.nsh`) and the "Delete app data"
   box never appear: the data folder (`%APPDATA%\com.zead.observatory`) is never touched. The
   files are written over the old ones in the same folder; shortcuts are not recreated (the old
   ones still point at the same exe); the WebView2 step is skipped (it was done by the first
   install). If Observatory were still running, passive mode closes it through the Restart
   Manager without asking.
4. `/R` starts Observatory again when the installer finishes.

No hook changes were needed: `check-installer.ps1` and `test-installer-safety.ps1` already
cover the in-place (upgrade) path, including `/UPDATE` with `/DELETEAPPDATA` deleting nothing.

**No downgrades through the updater.** The minisign signature covers the installer, not the
version label in `latest.json`, so an older signed installer could be served under a newer
label. `bundle.windows.allowDowngrades: false` (`tauri.conf.json`) makes the installer itself
compare its version with the installed one and stop (a message box, nothing changed) in silent,
passive and update mode, which is how every update runs (tauri-bundler 2.11.0, `installer.nsi`
`.onInit`). An interactive install by hand is not stopped: its "already installed" page greys
out "Do not uninstall" for an older version, so a deliberate downgrade means uninstalling first.
`check-installer.ps1` checks `!define ALLOWDOWNGRADES "false"`; a Rust test checks the config
and that the plugin gets no `version_comparator`. Every installer that can be served as an
update carries this check, because only installers built with `-Build` (S8b onward) have a
`.sig`.

### Rotating the key (only if it is lost or leaked)

`cargo tauri signer generate -w <new key file>`; put the new public key in `tauri.conf.json` and
`updates/mod.rs` (`PUBKEY`; a test checks they match); release. Copies with the old key cannot
verify the new release: their owners must install it by hand once.

## 14. Linux packages (S9)

Observatory for Linux is a `.deb` (Ubuntu, Debian and relatives) and an `.AppImage` (any
x86_64 distribution with glibc 2.35 or newer, built on Ubuntu 22.04). Neither is signed: Linux
has no Authenticode equivalent that a desktop checks, so `SHA256SUMS.txt` is how a download is
checked. They are built only by CI's Linux job (an agent's Windows PC can't build them).

### What the owner does at release time

1. Push the release commit and wait for CI to be green on both jobs.
2. Download the Linux job's artifact:

   ```
   gh run download <run id> --name observatory-linux-x86_64 --dir target\linux-release
   ```

   It holds `deb/Observatory_X.Y.Z_amd64.deb`, `appimage/Observatory_X.Y.Z_amd64.AppImage`,
   `SHA256SUMS-linux.txt` (compare those hashes with what the next step prints) and
   `system-libraries-linux.txt`.
3. Build and publish the Windows release as in section 13, adding `-LinuxDir`:

   ```
   powershell -ExecutionPolicy Bypass -File scripts\publish-release.ps1 -Build -LinuxDir target\linux-release
   ```

   The script checks there is exactly one `.deb` and one `.AppImage` in the folder (its
   subfolders included), named for this version, and that each really is one (the `!<arch>`
   and ELF headers), and that `system-libraries-linux.txt` is there; adds both packages to
   `SHA256SUMS.txt` and the packages, the AppImage's `.sig` and the versions list to the
   release's files. Without `-LinuxDir` the release is Windows only, as before.
4. **The AppImage is signed for the update notice.** With `-LinuxDir` the script runs, in the
   same window and with the same two variables as the Windows build:

   ```
   cargo tauri signer sign --app-version X.Y.Z <the AppImage>
   ```

   The CLI reads the key from `TAURI_SIGNING_PRIVATE_KEY_PATH` and its password from
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; the script never opens either (it clears
   `TAURI_SIGNING_PRIVATE_KEY` for that one call, since the CLI refuses both set). It writes
   `<AppImage>.sig`, checks it is a minisign signature made with the same key as the
   installer's, and adds `platforms.linux-x86_64` (that signature and the AppImage's release
   URL) to `latest.json`. Linux copies are then told a new version exists; Observatory on Linux
   still never downloads or installs it, it opens the releases page. CI never signs anything and
   never has the key. Without the key variables `-LinuxDir` stops before writing anything.

### `.deb` only (`-NoAppImage`; how 0.2.0 ships)

**Release 0.2.0 ships the `.deb` but not the `.AppImage`**: the AppImage bundles GPL system
libraries (libjbig0, Dazzle-1.0) and that question is still open. For it, do steps 1 and 2
above, then instead of step 3 run, in the window with the two key variables:

```
powershell -ExecutionPolicy Bypass -File scripts\publish-release.ps1 -Build -LinuxDir target\linux-release -NoAppImage
```

and, after checking the output and the test install (section 13 steps 3 and 4), the same with
`-Publish` in place of `-Build` (it publishes the installer built before, as in section 13; it
signs the `.deb` again, so run it in the same window with the key variables still set):

```
powershell -ExecutionPolicy Bypass -File scripts\publish-release.ps1 -Publish -LinuxDir target\linux-release -NoAppImage
```

With `-NoAppImage`:

- only the `.deb` is required: exactly one `Observatory_X.Y.Z_amd64.deb` in the folder, with
  the `!<arch>` header. It is added to `SHA256SUMS.txt` and the release's files.
- an `.AppImage` in the folder (CI's artifact still has one) is ignored and **not uploaded**;
  the output lists it as `ignored:`. Its old `.sig`, if any, is not uploaded either.
- `system-libraries-linux.txt` is neither required nor attached (it lists the AppImage's
  bundled libraries; the `.deb` uses the system's own).
- the `.deb` is signed instead of the AppImage, with the same command, the same key variables
  and the same checks (minisign, same key as the installer): `cargo tauri signer sign
  --app-version X.Y.Z <the .deb>` writes `<.deb>.sig`, which is attached, and
  `platforms.linux-x86_64` in `latest.json` gets that signature and the `.deb`'s release URL.
  Observatory on Linux reads only the version and notes from it (`tauri-plugin-updater` 2.10.1
  checks that `url` is a valid address; Observatory never downloads it and opens the releases
  page), so it doesn't matter which package the URL names.

`-NoAppImage` without `-LinuxDir` stops with a reason. Without `-NoAppImage`, `-LinuxDir`
behaves as described above (both packages, the AppImage signed, the versions list attached).

### How it installs and uninstalls

- `.deb`: `sudo apt install ./Observatory_X.Y.Z_amd64.deb` puts the program in
  `/usr/bin/observatory-app` with a menu entry; `sudo apt remove observatory` removes it.
- `.AppImage`: `chmod +x Observatory_X.Y.Z_amd64.AppImage`, then run it. Nothing is installed;
  deleting the file removes it. Ubuntu 22.04 and later need `libfuse2` for AppImages
  (`sudo apt install libfuse2`).
- **Uninstalling never deletes user data.** Neither package has a remove script that touches
  the data folder `~/.local/share/com.zead.observatory` (chats, settings, logs, backups); there
  is no "delete app data" option as in the Windows uninstaller. To remove the data too, delete
  that folder by hand.
- The NSIS installer, its hooks and `check-installer.ps1` are Windows only.

### What differs on Linux

`docs/HANDOFF.md` (S9) lists every behaviour difference and what was not tested; the tester's
guide is `docs/LINUX-TESTING.md`.
