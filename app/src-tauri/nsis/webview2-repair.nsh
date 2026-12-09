; Observatory: notices a WebView2 runtime that is registered but broken.
;
; The stock section (tauri-bundler 2.11.0, includes/webview2.nsh) reads the runtime's "pv"
; value and treats any non-empty value as installed. Microsoft's guidance is that a missing,
; empty or "0.0.0.0" value means the runtime is not installed (a failed or partly removed
; install can leave "0.0.0.0" behind). On such a PC the stock installer would skip WebView2
; and the app would not start. ObsWebView2NeedsRepair finds exactly that case: the stock
; check says "installed" but no per-machine or per-user value is a real version. The hook in
; hooks.nsh then runs the embedded bootstrapper before the stock section runs.
;
; Registry roots and keys are defines so the test harness can point them at a test key.
; See docs/RELEASING.md, "WebView2".

!include LogicLib.nsh
!include x64.nsh

!ifndef OBS_WV2_APPGUID
  !define OBS_WV2_APPGUID "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
!endif
!ifndef OBS_WV2_MACHINE_ROOT
  !define OBS_WV2_MACHINE_ROOT HKLM
!endif
!ifndef OBS_WV2_MACHINE_KEY_X64
  !define OBS_WV2_MACHINE_KEY_X64 "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\${OBS_WV2_APPGUID}"
!endif
!ifndef OBS_WV2_MACHINE_KEY_X86
  !define OBS_WV2_MACHINE_KEY_X86 "SOFTWARE\Microsoft\EdgeUpdate\Clients\${OBS_WV2_APPGUID}"
!endif
!ifndef OBS_WV2_USER_ROOT
  !define OBS_WV2_USER_ROOT HKCU
!endif
!ifndef OBS_WV2_USER_KEY
  !define OBS_WV2_USER_KEY "SOFTWARE\Microsoft\EdgeUpdate\Clients\${OBS_WV2_APPGUID}"
!endif

; Pushes 1 when the runtime must be repaired, else 0. Under it, a detail for the log:
; "<per-machine pv>|<per-user pv>". Uses no registers outside the saved ones.
!macro OBS_WEBVIEW2_REPAIR_FUNCTION
Function ObsWebView2NeedsRepair
  Push $R0
  Push $R1
  Push $R2

  ${If} ${RunningX64}
    ReadRegStr $R0 ${OBS_WV2_MACHINE_ROOT} "${OBS_WV2_MACHINE_KEY_X64}" "pv"
  ${Else}
    ReadRegStr $R0 ${OBS_WV2_MACHINE_ROOT} "${OBS_WV2_MACHINE_KEY_X86}" "pv"
  ${EndIf}
  ReadRegStr $R1 ${OBS_WV2_USER_ROOT} "${OBS_WV2_USER_KEY}" "pv"

  StrCpy $R2 0
  ; The stock check: the first non-empty value counts as installed.
  ${If} $R0 != ""
  ${OrIf} $R1 != ""
    ; Microsoft's check: installed only if either value is a real version.
    ${If} $R0 == ""
    ${OrIf} $R0 == "0.0.0.0"
      ${If} $R1 == ""
      ${OrIf} $R1 == "0.0.0.0"
        StrCpy $R2 1
      ${EndIf}
    ${EndIf}
  ${EndIf}

  StrCpy $R0 "$R0|$R1"
  ; Stack is saved R2, saved R1, saved R0. Restore all three, leaving result over detail.
  Exch $R2  ; result, R1, R0 on the stack; $R2 restored
  Exch 1    ; R1, result, R0
  Pop $R1   ; result, R0; $R1 restored
  Exch 1    ; R0, result
  Exch $R0  ; detail, result; $R0 restored
  Exch 1    ; result, detail
FunctionEnd
!macroend
