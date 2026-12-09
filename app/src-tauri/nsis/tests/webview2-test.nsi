; Headless test harness for ../webview2-repair.nsh. Built and run only by
; scripts/test-installer-safety.ps1, which passes /DOBS_WV2_TEST_KEY=<key under HKCU> and fills
; <key>\machine and <key>\user with "pv" values for each case. Nothing is installed.
;
;   test.exe /OUT=<file>    writes "<needs repair>|<machine pv>|<user pv>"

Unicode true
Target x86-unicode
RequestExecutionLevel user
SilentInstall silent
Name "Observatory WebView2 check test"
OutFile "${OUTFILE}"

!include LogicLib.nsh
!include FileFunc.nsh

!define OBS_WV2_MACHINE_ROOT HKCU
!define OBS_WV2_MACHINE_KEY_X64 "${OBS_WV2_TEST_KEY}\machine"
!define OBS_WV2_MACHINE_KEY_X86 "${OBS_WV2_TEST_KEY}\machine"
!define OBS_WV2_USER_ROOT HKCU
!define OBS_WV2_USER_KEY "${OBS_WV2_TEST_KEY}\user"
!include "${OBS_NSIS_DIR}\webview2-repair.nsh"
!insertmacro OBS_WEBVIEW2_REPAIR_FUNCTION

Var Out
Var Handle

Section
  ${GetParameters} $R9
  ${GetOptions} $R9 "/OUT=" $Out
  StrCpy $R0 "R0 kept"
  StrCpy $R1 "R1 kept"
  StrCpy $R2 "R2 kept"
  Call ObsWebView2NeedsRepair
  Pop $0
  Pop $1
  ; The function must leave the caller's registers alone
  ${If} $R0 != "R0 kept"
  ${OrIf} $R1 != "R1 kept"
  ${OrIf} $R2 != "R2 kept"
    StrCpy $0 "registers-changed"
  ${EndIf}
  FileOpen $Handle $Out w
  FileWriteUTF16LE $Handle "$0|$1"
  FileClose $Handle
SectionEnd
