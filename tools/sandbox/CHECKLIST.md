# Observatory installer checklist (Windows Sandbox)

For the owner to run by hand (decision D23). Agents never start Windows Sandbox, enable
Windows features or run the installer. Everything inside the Sandbox is thrown away when its
window closes, so closing and reopening it gives a clean PC again.

Write PASS or FAIL in the box of every step, with a note for anything unexpected. A step that
could not be done is NOT TESTED, never PASS.

Paths used below (inside the Sandbox):

| Name | Path |
|---|---|
| Kit (read-only) | `C:\Users\WDAGUtilityAccount\Desktop\ObservatoryTest` |
| Installer | `<Kit>\installer\Observatory_0.0.1_x64-setup.exe` (version may differ) |
| Upgrade installer | `<Kit>\upgrade\...` (only if the kit was made with `-UpgradeInstaller`) |
| Install folder | `%LOCALAPPDATA%\Observatory` |
| Data folder | `%APPDATA%\com.zead.observatory` (chats, settings, logs, ...) |
| WebView profile | `%LOCALAPPDATA%\com.zead.observatory` |

## 0. On the host, before opening the Sandbox

| # | Do | Expected | Result |
|---|---|---|---|
| 0.1 | From `app\src-tauri`: `cargo tauri build --bundles nsis -- --locked --offline` | Build ends with `Finished 1 bundle` | [ ] |
| 0.2 | `powershell -File scripts\check-installer.ps1` | `All installer checks passed.` | [ ] |
| 0.3 | Optional, for steps 5 and 6: build a newer test installer (see `docs/RELEASING.md`, "Test build for the upgrade steps"), keep it outside `target\`. | A second `.exe` with a higher version | [ ] |
| 0.4 | `powershell -File tools\sandbox\prepare-kit.ps1` (add `-UpgradeInstaller <path>` for 0.3) | Prints the kit contents and the `.wsb` to open | [ ] |
| 0.5 | Open `target\sandbox-kit\observatory-test.wsb` | Sandbox starts; `ObservatoryTest` is on its desktop | [ ] |
| 0.6 | In the Sandbox, try to create a file inside `ObservatoryTest` | Refused (the folder is read-only) | [ ] |
| 0.7 | In the Sandbox, open Edge and try any web site | No network | [ ] |

Open PowerShell in the Sandbox for the command steps (Start, type `powershell`).

## 1. Check the download

| # | Do | Expected | Result |
|---|---|---|---|
| 1.1 | `cd $HOME\Desktop\ObservatoryTest\installer; Get-Content SHA256SUMS.txt; (Get-FileHash .\Observatory_*_x64-setup.exe).Hash` | The two hashes are the same (case aside) | [ ] |
| 1.2 | Right-click the installer > Properties > Digital Signatures | No such tab (unsigned build, expected for private use) | [ ] |

## 2. Fresh install, interactive

| # | Do | Expected | Result |
|---|---|---|---|
| 2.1 | Double-click the installer | Possibly SmartScreen "Windows protected your PC" (unsigned); More info > Run anyway. Welcome page, Observatory icon in the title bar | [ ] |
| 2.2 | Next | No "Already installed" page. Folder page proposes `C:\Users\WDAGUtilityAccount\AppData\Local\Observatory` | [ ] |
| 2.3 | Install, then "Show details" | No line about downloading WebView2 (the runtime is already present; see 9) | [ ] |
| 2.4 | Finish page | "Create desktop shortcut" and "Run Observatory" boxes. Tick both, Finish | [ ] |
| 2.5 | | Observatory opens. Monitor shows CPU and memory (no GPU in the Sandbox is fine); Chat says Ollama is not reachable (no Ollama, no network: expected) | [ ] |
| 2.6 | Start menu: type Observatory | Entry "Observatory" with the app icon; it starts the app | [ ] |
| 2.7 | Desktop | "Observatory" shortcut with the app icon | [ ] |
| 2.8 | Settings > Apps > Installed apps, find Observatory | Name **Observatory**, publisher **zead**, version **0.0.1** (the version you built), no "Modify" | [ ] |
| 2.9 | `Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Observatory \| Select DisplayName,Publisher,DisplayVersion,InstallLocation` | Observatory, zead, 0.0.1, `"C:\Users\WDAGUtilityAccount\AppData\Local\Observatory"` | [ ] |
| 2.10 | `dir $env:LOCALAPPDATA\Observatory` | Exactly: `observatory-app.exe`, `uninstall.exe`, `LICENSE-MIT`, `LICENSE-APACHE`, `THIRD-PARTY-NOTICES.md`, `THIRD-PARTY-LICENSES.txt` | [ ] |
| 2.11 | Open `THIRD-PARTY-LICENSES.txt` in Notepad | Starts with "THIRD-PARTY LICENCES"; has the pdf.js section, Apache-2.0, MIT and MPL-2.0 texts | [ ] |
| 2.12 | In the app: Settings > General (or wherever the version is shown) | Same version as 2.8 | [ ] |
| 2.13 | `dir $env:APPDATA\com.zead.observatory` | Data folder exists (settings, logs, `observatory.lock`) | [ ] |

## 3. Duplicate launch and data lock (app still running)

| # | Do | Expected | Result |
|---|---|---|---|
| 3.1 | Minimise Observatory, then start it again from the Start menu | No second window; the running one comes back to the front | [ ] |
| 3.2 | Start it again from the desktop shortcut | Same | [ ] |
| 3.3 | Task Manager > Details | One `observatory-app.exe` (plus `msedgewebview2.exe` helpers) | [ ] |
| 3.4 | In File Explorer, try to delete `%APPDATA%\com.zead.observatory\observatory.lock` | Windows refuses: the file is open in Observatory | [ ] |

## 4. Reinstall the same version (data kept)

| # | Do | Expected | Result |
|---|---|---|---|
| 4.1 | Close Observatory. Copy `<Kit>\fixtures\good-data\chats\*.json` into `%APPDATA%\com.zead.observatory\chats\` | | [ ] |
| 4.2 | Start Observatory, open Chat | "Sandbox test chat (synthetic)" is listed and opens. Close the app | [ ] |
| 4.3 | Run the same installer again | "Already Installed" page: "Add/Reinstall components" (selected) and "Uninstall Observatory" | [ ] |
| 4.4 | Keep "Add/Reinstall", Next, Install, Finish | Installs over the old copy; the synthetic chat is still there | [ ] |
| 4.5 | Run the installer again, choose "Uninstall Observatory", Next | The old version is removed **without** its confirmation page and **without** any "delete" box; the window closes by itself, then the install continues | [ ] |
| 4.6 | Finish, start Observatory | The synthetic chat is still there; Start menu and desktop shortcuts still work | [ ] |
| 4.7 | With Observatory **running**, run the installer, choose "Uninstall Observatory", Next | A message says Observatory is running and offers to close it (it is not closed silently). Cancel leaves everything as it was | [ ] |

## 5. Upgrade (needs the newer test installer from 0.3)

| # | Do | Expected | Result |
|---|---|---|---|
| 5.1 | Close Observatory. Run `<Kit>\upgrade\...exe` | Page says an older version is installed; first choice reads "Uninstall the old version first (your chats and settings are kept)" and is selected | [ ] |
| 5.2 | Next | The old uninstaller runs **without** a confirmation page or "delete" box and closes by itself; the install continues | [ ] |
| 5.3 | Finish, start Observatory | Synthetic chat still there; version shown is the new one; Add/Remove shows the new version | [ ] |
| 5.4 | `dir $env:LOCALAPPDATA\Observatory` | Same six files as 2.10, no leftovers | [ ] |
| 5.5 | Settings > Apps > Observatory | Version is the new one, publisher zead | [ ] |

## 6. Downgrade

| # | Do | Expected | Result |
|---|---|---|---|
| 6.1 | Run the 0.0.1 installer over the newer version | Page says a newer version is installed; both choices offered (downgrades are allowed) | [ ] |
| 6.2 | Choose "Do not uninstall", Next, Install | Installs; Add/Remove shows 0.0.1; synthetic chat still there | [ ] |
| 6.3 | Run the newer installer, choose "Do not uninstall" | Upgrade over the top works too; chat still there | [ ] |

## 7. Damaged data at start-up

| # | Do | Expected | Result |
|---|---|---|---|
| 7.1 | Close Observatory. Copy `<Kit>\fixtures\damaged-settings\settings.json` over `%APPDATA%\com.zead.observatory\settings.json` | | [ ] |
| 7.2 | Start Observatory | It starts with default settings and says the settings file was damaged; a `settings.damaged-<time>.json` copy exists in the data folder; nothing was deleted | [ ] |
| 7.3 | Close. Rename the `chats` folder to `chats.real`, copy `<Kit>\fixtures\chats-as-file\chats` (a file) into the data folder | | [ ] |
| 7.4 | Start Observatory | An error page explains that `chats` is a file, not a folder; the app does not crash and does not delete or overwrite the file | [ ] |
| 7.5 | Close, delete the `chats` file, rename `chats.real` back, start | Back to normal; the synthetic chat is there | [ ] |

## 8. Uninstall, data kept and data removed

| # | Do | Expected | Result |
|---|---|---|---|
| 8.1 | Close Observatory. Settings > Apps > Observatory > Uninstall | Confirmation page with the box "Also delete my chats and settings (cannot be undone)", **unticked** | [ ] |
| 8.2 | Leave it unticked, Uninstall | Install folder gone (or empty), Start menu and desktop shortcuts gone, Add/Remove entry gone | [ ] |
| 8.3 | `dir $env:APPDATA\com.zead.observatory\chats` | Still there, synthetic chat included | [ ] |
| 8.4 | Install again (interactive), then Settings > Apps > Observatory > Uninstall, **tick** the box, Uninstall | Uninstall completes without any warning | [ ] |
| 8.5 | `Test-Path $env:APPDATA\com.zead.observatory, $env:LOCALAPPDATA\com.zead.observatory, HKCU:\Software\zead\Observatory` | `False False False` | [ ] |

## 9. WebView2 already present

| # | Do | Expected | Result |
|---|---|---|---|
| 9.1 | `Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -Name pv` | A version number (the runtime is installed) | [ ] |
| 9.2 | Compare with 2.3 | The installer did not try to download WebView2 (it could not have: no network) and the install succeeded | [ ] |

A PC **without** WebView2 cannot be tested here (the Sandbox always has it, and has no
network for the download). See `docs/RELEASING.md`, "WebView2".

## 10. Junction safety (the delete box never follows a link)

| # | Do | Expected | Result |
|---|---|---|---|
| 10.1 | Install again, start Observatory once, close it | Data folder exists | [ ] |
| 10.2 | `mkdir $HOME\Desktop\outside; Set-Content $HOME\Desktop\outside\keep.txt 'must survive'` | | [ ] |
| 10.3 | `cmd /c mklink /J "%APPDATA%\com.zead.observatory\link-test" "%USERPROFILE%\Desktop\outside"` | "Junction created" | [ ] |
| 10.4 | Uninstall from Settings > Apps, **tick** the box, Uninstall | A message says Observatory did **not** delete `...\Roaming\com.zead.observatory`, names `...\link-test` as a link, and says to delete the folder by hand | [ ] |
| 10.5 | `Get-Content $HOME\Desktop\outside\keep.txt` | `must survive` | [ ] |
| 10.6 | `dir $env:APPDATA\com.zead.observatory` | Still there, untouched (chats, settings, the link) | [ ] |
| 10.7 | `Test-Path $env:LOCALAPPDATA\com.zead.observatory` | `False` (that folder had no link, so it was deleted) | [ ] |

## 11. Silent install and uninstall (close and reopen the Sandbox first for a clean PC)

| # | Do | Expected | Result |
|---|---|---|---|
| 11.1 | `& "$HOME\Desktop\ObservatoryTest\installer\Observatory_0.0.1_x64-setup.exe" /S; $LASTEXITCODE` (wait about 10 s) | No window; exit code 0 | [ ] |
| 11.2 | Check as in 2.6 to 2.10 | Installed in `%LOCALAPPDATA%\Observatory`; Start menu **and** desktop shortcut (silent mode always makes one); Add/Remove entry correct | [ ] |
| 11.3 | Start Observatory once, copy the synthetic chat in as in 4.1, close it | | [ ] |
| 11.4 | Run the same `/S` command again | Silent reinstall over the top; chat kept | [ ] |
| 11.5 | `& "$env:LOCALAPPDATA\Observatory\uninstall.exe" /S` (wait about 10 s) | Uninstalled; data folder and chat **kept** | [ ] |
| 11.6 | Silent install again, then `& "$env:LOCALAPPDATA\Observatory\uninstall.exe" /S /DELETEAPPDATA` | Both data folders removed (no links in them) | [ ] |
| 11.7 | `& <installer> /S /D=C:\ObsTest` (`/D=` must be last) | Installed in `C:\ObsTest`; Add/Remove InstallLocation says so | [ ] |
| 11.8 | Run the installer again with no `/D=` (interactive) | Folder page proposes `C:\ObsTest` (the recorded location) | [ ] |

## Result

| | |
|---|---|
| Build tested (file name and SHA-256) | |
| Date | |
| Steps PASS / FAIL / NOT TESTED | |
| Notes | |
