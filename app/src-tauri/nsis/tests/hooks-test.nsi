; Headless test harness for ../hooks.nsh. Built and run only by scripts/test-installer-safety.ps1.
;
; It includes the real hooks.nsh the way the Tauri template does (before the template's
; variables), declares the template variables the hooks use, and runs the uninstall-side hooks
; around a stand-in for the template's guarded `RmDir /r` block that only records whether it
; would have run. NSIS_HOOK_POSTUNINSTALL is never inserted here, because it names the real
; %APPDATA% folders; its reporting macro runs on a folder under %TEMP% instead.
;
;   test.exe /OUT=<folder>                   writes <folder>\uninstall.exe
;   uninstall.exe /S /OUT=<file> /TARGET=<folder> [/DELETEAPPDATA] [_?=<folder>]
;       writes "upgrade|update|passive-after-gui-init|passive-after-hook|requested|template-flag|template-would-delete|remove-status"

Unicode true
Target x86-unicode
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall silent
Name "Observatory hooks test"
OutFile "${OUTFILE}"
InstallDir "$TEMP\observatory-hooks-test-unused"

!include LogicLib.nsh
!include FileFunc.nsh

; What the template defines before it includes the hooks, and later
!define TAURIDIR "${OBS_TAURI_DIR}"
!define INSTALLWEBVIEW2MODE "embedBootstrapper"
!define WEBVIEW2INSTALLERARGS "/silent"
; Only compiled in; the repair section never reaches it (see the registry keys below)
!define WEBVIEW2BOOTSTRAPPERPATH "${OBS_TAURI_DIR}\nsis\tests\hooks-test.nsi"
; The WebView2 repair section is declared by NSIS_HOOK_PREFINISHPAGE and runs in this test's
; install step. Point it at keys that never exist, so it decides "no repair" and does nothing;
; webview2-test.nsi tests the decision itself.
!define OBS_WV2_MACHINE_ROOT HKCU
!define OBS_WV2_MACHINE_KEY_X64 "Software\ObservatoryNsisTest-absent\machine"
!define OBS_WV2_MACHINE_KEY_X86 "Software\ObservatoryNsisTest-absent\machine"
!define OBS_WV2_USER_KEY "Software\ObservatoryNsisTest-absent\user"
!include "${TAURIDIR}\nsis\hooks.nsh"
!define PRODUCTNAME "Observatory"
!define BUNDLEID "com.zead.observatory"

; The template's own variables, declared after the hooks as in installer.nsi
Var PassiveMode
Var UpdateMode
Var DeleteAppDataCheckboxState

; Where the template expands NSIS_HOOK_PREFINISHPAGE (at top level)
!insertmacro NSIS_HOOK_PREFINISHPAGE

; Stand-ins for the template's language strings the repair section uses
LangString installingWebview2 1033 "Installing WebView2..."
LangString webview2InstallSuccess 1033 "WebView2 installed successfully"
LangString webview2AbortError 1033 "Failed to install WebView2!"

Var Out
Var Target
Var PassiveAfterGuiInit
Var TemplateWouldDelete
Var Handle

Section
  ${GetParameters} $R9
  ${GetOptions} $R9 "/OUT=" $Out
  WriteUninstaller "$Out\uninstall.exe"
SectionEnd

Section Uninstall
  ; As the template's un.onInit
  StrCpy $PassiveMode 0
  StrCpy $UpdateMode 0
  StrCpy $DeleteAppDataCheckboxState 0
  ${GetParameters} $R9
  ${GetOptions} $R9 "/DELETEAPPDATA" $R8
  ${IfNot} ${Errors}
    StrCpy $DeleteAppDataCheckboxState 1
  ${EndIf}
  ${GetOptions} $R9 "/OUT=" $Out
  ${GetOptions} $R9 "/TARGET=" $Target

  ; MUI calls this from un.onGUIInit in a windowed uninstall; call it here to test it silently
  Call un.ObsUninstallGuiInit
  StrCpy $PassiveAfterGuiInit $PassiveMode

  !insertmacro NSIS_HOOK_PREUNINSTALL

  ; Stand-in for the template's block around its two `RmDir /r` lines
  StrCpy $TemplateWouldDelete 0
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    StrCpy $TemplateWouldDelete 1
  ${EndIf}

  ; The reporting macro NSIS_HOOK_POSTUNINSTALL uses, on a test folder, only when asked to delete
  StrCpy $ObsRemoveStatus "not-run"
  ${If} $ObsDeleteDataRequested = 1
    !insertmacro OBS_REMOVE_DATA_FOLDER "$Target"
  ${EndIf}

  FileOpen $Handle $Out w
  FileWriteUTF16LE $Handle "$ObsUpgradeUninstall|$UpdateMode|$PassiveAfterGuiInit|$PassiveMode|$ObsDeleteDataRequested|$DeleteAppDataCheckboxState|$TemplateWouldDelete|$ObsRemoveStatus"
  FileClose $Handle
SectionEnd
