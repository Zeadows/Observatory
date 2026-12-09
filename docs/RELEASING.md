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
`tauri.conf.json` with a different value or a crate stops inheriting it.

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

Output: `target\release\bundle\nsis\Observatory_<version>_x64-setup.exe` (about 4.4 MiB).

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
hook positions, the guarded `RmDir /r`, WebView2 mode, install folder logic, shipped licence
files, our English strings against the bundler's, and a recompile with warnings as errors. It
prints the installer's size and SHA-256.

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

regenerates `THIRD-PARTY-NOTICES.md` (crate, version, licence, source; plus pdf.js) and
`THIRD-PARTY-LICENSES.txt` (every distinct licence text once, the crates under it with their
copyright lines, crates without a licence file, and pdf.js's two LICENSE files), offline, from
`cargo metadata --filter-platform x86_64-pc-windows-msvc` and the crate sources in the cargo
registry. Both files ship in the installer. `-Check` only reports whether they are current; the
gate and CI run it, so a dependency change without regenerated files fails.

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
recognises that case: NSIS only ever runs an uninstaller in its own folder when `_?=` is given
(otherwise it copies itself to `%TEMP%` first), so "running in place" means "an installer is
replacing this version". It then behaves like Tauri's update mode (`/UPDATE`): no confirmation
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
(access error, path longer than the classic limit). Proved headlessly by
`scripts/test-installer-safety.ps1` (temporary folders only, real junctions; symbolic links are
tested when the user may create them).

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

`webviewInstallMode` is `downloadBootstrapper` (stated explicitly in `tauri.conf.json`). The
installer reads the runtime's version from
`HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`
(`pv`), then the same key under HKCU. Only when both are empty does it download Microsoft's
bootstrapper to `%TEMP%` and run it with `/silent /install`; a failed download or install stops
the installer with "Failed to install WebView2! The app can't run without it." Windows 11 always
has the runtime, so on the owner's PC nothing is downloaded.

Two weaknesses of the stock template, found in S4 and **not tested** (they need a PC without
WebView2):
- The download uses NSIS's `NSISdl` plugin, which only speaks plain HTTP: it drops the `https://`
  of Microsoft's link and connects to port 80 (NSIS source, `Contrib/NSISdl/httpget.cpp`), and the
  bootstrapper is run without checking its signature. The download may fail, or be open to
  tampering on the network. `embedBootstrapper` (about 1.8 MB more, the bootstrapper is fetched once
  at build time and shipped inside the installer) avoids it; it needs one online build. Owner's
  decision.
- A `pv` of `0.0.0.0` (left by a broken runtime uninstall) counts as installed, although
  Microsoft's guidance treats it as missing.

**Offline installer, later.** To build a variant that needs no internet on a PC without WebView2
(about 127 MB bigger), without changing `tauri.conf.json`:

```
cd app\src-tauri
cargo tauri build --bundles nsis --config "{\"bundle\":{\"windows\":{\"webviewInstallMode\":{\"type\":\"offlineInstaller\",\"silent\":true}}}}" -- --locked --offline
```

The first such build downloads Microsoft's offline runtime installer into `%LOCALAPPDATA%\tauri`
(so it is online once). Rename the result (for example `Observatory_X.Y.Z_x64-offline-setup.exe`)
before building the normal one, which uses the same file name, and give it its own line in
`SHA256SUMS.txt`.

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

**Signed updates.** An in-app updater would use `tauri-plugin-updater` (a new crate: needs the
owner's approval), a minisign key pair (`cargo tauri signer generate`; losing the private key means
installed copies can never update again; never commit it), `createUpdaterArtifacts: true`, the
public key in `tauri.conf.json` and an HTTPS endpoint. It makes the app contact the internet,
which conflicts with the local-first principle, so if it is ever added it should be a manual
"Check for updates" button, off by default and shown in the transparency log. Until then:
versioned installers with `SHA256SUMS.txt`.

## 12. CI

`.github/workflows/ci.yml` runs on `windows-latest` for every push and pull request: checkout,
rustc 1.100.1 with rustfmt and clippy, Node 24, a cargo cache keyed on `Cargo.lock`,
`cargo fetch --locked`, fmt, clippy `-D warnings`, `cargo test --workspace --locked`, the UI tests,
a release build of `observatory-app` and `update-third-party.ps1 -Check`. Read-only token
(`permissions: contents: read`), no secrets, nothing uploaded. Tests that need the real Ollama
stay `#[ignore]`d.

Third-party actions are pinned to full commit SHAs (looked up 2026-12-09):

| Action | Tag | Commit |
|---|---|---|
| actions/checkout | v7.0.1 | `3d3c42e5aac5ba805825da76410c181273ba90b1` |
| actions/setup-node | v7.1.0 | `949feb2413d6458794dcd2491c4babbbce0c15c1` |
| actions/cache | v6.1.0 | `55cc8345863c7cc4c66a329aec7e433d2d1c52a9` |

To update one, look up the new tag's commit (`https://api.github.com/repos/<owner>/<repo>/commits/<tag>`),
prefer a release at least two weeks old, and change the SHA and the comment together.
