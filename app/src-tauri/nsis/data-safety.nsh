; Observatory: functions that keep the uninstaller from deleting the wrong thing (decisions D5
; and the S4 upgrade rule). Used by `hooks.nsh` (the real uninstaller) and by
; `tests/data-safety-test.nsi` (the headless test run by `scripts/test-installer-safety.ps1`).
;
; Insert the functions with a prefix: "un." for uninstaller code, "" for installer code.
;   !insertmacro OBS_DATA_SAFETY_FUNCTIONS "un."
;   !insertmacro OBS_UPGRADE_DETECT_FUNCTION      ; uninstaller only
;
; Nothing here follows a link. A folder is only deleted when neither it nor anything inside it
; is a reparse point (junction, symbolic link, mount point, cloud placeholder and the like) and
; every entry could be inspected. Anything the check cannot read counts as unsafe, so a path
; that is too long, a folder that cannot be listed or an access error all mean "do not delete".

!ifndef OBS_DATA_SAFETY_INCLUDED
!define OBS_DATA_SAFETY_INCLUDED

!include LogicLib.nsh

!define OBS_ATTR_DIRECTORY 0x10
!define OBS_ATTR_REPARSE_POINT 0x400
!define OBS_ERROR_FILE_NOT_FOUND 2
!define OBS_ERROR_PATH_NOT_FOUND 3

!macro OBS_DATA_SAFETY_FUNCTIONS UN

; Looks below a folder for the first entry that is a reparse point or that could not be
; inspected. Never descends into a reparse point.
; Stack in: folder. Stack out: "" when every entry is a plain file or folder, else that entry.
Function ${UN}ObsFindUnsafeEntry
  Exch $R0 ; folder
  Push $R1 ; FindFirst handle
  Push $R2 ; entry name
  Push $R3 ; attributes
  Push $R4 ; result
  Push $R5 ; scratch

  StrCpy $R4 ""
  ClearErrors
  FindFirst $R1 $R2 "$R0\*"
  ${If} ${Errors}
    ; Even an empty folder lists "." and "..", so an error means it could not be read
    StrCpy $R4 "$R0"
  ${Else}
    ${DoWhile} $R2 != ""
      ${If} $R2 != "."
      ${AndIf} $R2 != ".."
        ; The path goes through a register so that no character in a file name can reach
        ; the System plugin's own parser
        StrCpy $R5 "$R0\$R2"
        System::Call 'kernel32::GetFileAttributesW(w R5) i .R3'
        ${If} $R3 = -1
          StrCpy $R4 "$R0\$R2"
          ${ExitDo}
        ${EndIf}
        IntOp $R5 $R3 & ${OBS_ATTR_REPARSE_POINT}
        ${If} $R5 <> 0
          StrCpy $R4 "$R0\$R2"
          ${ExitDo}
        ${EndIf}
        IntOp $R5 $R3 & ${OBS_ATTR_DIRECTORY}
        ${If} $R5 <> 0
          Push "$R0\$R2"
          Call ${UN}ObsFindUnsafeEntry
          Pop $R4
          ${If} $R4 != ""
            ${ExitDo}
          ${EndIf}
        ${EndIf}
      ${EndIf}
      ClearErrors
      FindNext $R1 $R2
      ${If} ${Errors}
        ${ExitDo}
      ${EndIf}
    ${Loop}
    FindClose $R1
  ${EndIf}

  StrCpy $R0 $R4
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Exch $R0
FunctionEnd

; Deletes one app-data folder, only when that is safe.
; Stack in: push the expected folder name first, then the full path.
; Stack out: the status on top, then a detail. Status is one of
;   "removed"  the folder and everything in it are gone (detail empty)
;   "absent"   there was nothing to delete (detail empty)
;   "partial"  the check passed but some entries could not be deleted (detail: the folder)
;   "refused"  nothing was deleted (detail: why, in words for the user)
Function ${UN}ObsRemoveDataFolder
  Exch $R0 ; path
  Exch
  Exch $R1 ; expected folder name
  Push $R2 ; scratch
  Push $R3 ; scratch
  Push $R4 ; status
  Push $R5 ; detail

  StrCpy $R4 "refused"
  StrCpy $R5 ""

  ; 1. The path must be a plain absolute path on a drive (C:\...), not a network, device or
  ;    relative path, and must already be in its canonical form (no "..", ".", "/" or
  ;    trailing dots and spaces that Windows would rewrite).
  StrCpy $R2 $R0 2
  StrCpy $R3 $R0 1 1
  ${If} $R1 == ""
    StrCpy $R5 "The uninstaller was given no folder name to check."
    Goto obs_done
  ${EndIf}
  ${If} $R2 == "\\"
    StrCpy $R5 "It is a network or device path, which the uninstaller never deletes."
    Goto obs_done
  ${EndIf}
  StrCpy $R2 $R0 2 1
  ${If} $R3 != ":"
  ${OrIf} $R2 != ":\"
    StrCpy $R5 "It is not a full path on a drive."
    Goto obs_done
  ${EndIf}
  System::Call 'kernel32::GetFullPathNameW(w R0, i ${NSIS_MAX_STRLEN}, w .R2, p 0) i .R3'
  ${If} $R3 = 0
  ${OrIf} $R3 >= ${NSIS_MAX_STRLEN}
  ${OrIf} $R2 != $R0
    StrCpy $R5 "Windows reads the path differently from how it is written."
    Goto obs_done
  ${EndIf}

  ; 2. The last part of the path must be the expected folder name, exactly.
  StrLen $R3 "\$R1"
  IntOp $R3 0 - $R3
  StrCpy $R2 $R0 "" $R3
  ${If} $R2 != "\$R1"
    StrCpy $R5 "It is not the folder the uninstaller expected ($R1)."
    Goto obs_done
  ${EndIf}

  ; 3. The folder itself: absent is fine, a link or a file is not.
  System::Call 'kernel32::GetFileAttributesW(w R0) i .R3 ?e'
  Pop $R2 ; last error
  ${If} $R3 = -1
    ${If} $R2 = ${OBS_ERROR_FILE_NOT_FOUND}
    ${OrIf} $R2 = ${OBS_ERROR_PATH_NOT_FOUND}
      StrCpy $R4 "absent"
    ${Else}
      StrCpy $R5 "The uninstaller could not inspect it (Windows error $R2)."
    ${EndIf}
    Goto obs_done
  ${EndIf}
  IntOp $R2 $R3 & ${OBS_ATTR_REPARSE_POINT}
  ${If} $R2 <> 0
    StrCpy $R5 "The folder itself is a link (a junction or symbolic link) to another place."
    Goto obs_done
  ${EndIf}
  IntOp $R2 $R3 & ${OBS_ATTR_DIRECTORY}
  ${If} $R2 = 0
    StrCpy $R5 "It is a file, not a folder."
    Goto obs_done
  ${EndIf}

  ; 4. Everything inside it.
  Push $R0
  Call ${UN}ObsFindUnsafeEntry
  Pop $R2
  ${If} $R2 != ""
    StrCpy $R5 "It contains a link (a junction or symbolic link) or an item the uninstaller could not check: $R2"
    Goto obs_done
  ${EndIf}

  ; 5. Safe: delete it.
  RMDir /r "$R0"
  System::Call 'kernel32::GetFileAttributesW(w R0) i .R3'
  ${If} $R3 = -1
    StrCpy $R4 "removed"
  ${Else}
    StrCpy $R4 "partial"
    StrCpy $R5 "$R0"
  ${EndIf}

  obs_done:
  StrCpy $R0 $R4
  StrCpy $R1 $R5
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Exch $R1 ; detail, under the status
  Exch
  Exch $R0 ; status, on top
FunctionEnd

!macroend

; 1 when this uninstaller runs from inside the install folder, 0 otherwise.
;
; NSIS never runs an uninstaller's code where it was started unless the command line carries
; `_?=<folder>`: without it the stub copies itself to %TEMP%\~nsu*.tmp and runs that copy
; (Source/exehead/Main.c). The only thing that passes `_?=` is an installer replacing this
; version (the Tauri reinstall page: "Uninstall before installing" on an upgrade or downgrade,
; "Uninstall" on a reinstall), so "in place" means "an installer is replacing this version".
; Stack out: 1 or 0.
!macro OBS_UPGRADE_DETECT_FUNCTION
Function un.ObsIsInPlaceUninstall
  Push $R0
  StrCpy $R0 0
  ${If} $EXEDIR == $INSTDIR
    StrCpy $R0 1
  ${EndIf}
  Exch $R0
FunctionEnd
!macroend

!endif ; OBS_DATA_SAFETY_INCLUDED
