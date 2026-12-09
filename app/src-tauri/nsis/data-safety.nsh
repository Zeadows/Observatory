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
!include FileFunc.nsh

!define OBS_ATTR_DIRECTORY 0x10
!define OBS_ATTR_REPARSE_POINT 0x400
!define OBS_ERROR_FILE_NOT_FOUND 2
!define OBS_ERROR_PATH_NOT_FOUND 3
!define OBS_ERROR_NO_MORE_FILES 18
; sizeof(WIN32_FIND_DATAW): 11 DWORDs, MAX_PATH and 14 UTF-16 code units
!define OBS_FIND_DATA_SIZE 592
!define OBS_INVALID_HANDLE -1

!macro OBS_DATA_SAFETY_FUNCTIONS UN

; Looks below a folder for the first entry that is a reparse point or that could not be
; inspected. Never descends into a reparse point. Fails closed: if listing a folder fails for
; any reason other than "no more entries" (ERROR_NO_MORE_FILES), that folder is the result.
; Uses FindFirstFileW/FindNextFileW directly, because NSIS's own FindNext reports every error,
; including a real one, as the end of the listing.
; Stack in: folder. Stack out: "" when every entry is a plain file or folder, else that entry.
Function ${UN}ObsFindUnsafeEntry
  Exch $R0 ; folder
  Push $R1 ; find handle
  Push $R2 ; entry name
  Push $R3 ; attributes
  Push $R4 ; result
  Push $R5 ; scratch
  Push $R6 ; WIN32_FIND_DATAW buffer
  Push $R7 ; last error

  StrCpy $R4 ""
  StrCpy $R1 ""
  System::Alloc ${OBS_FIND_DATA_SIZE}
  Pop $R6
  ${If} $R6 = 0
    StrCpy $R4 "$R0"
    Goto obs_find_done
  ${EndIf}

  ; The path goes through a register so that no character in a file name can reach the
  ; System plugin's own parser
  StrCpy $R5 "$R0\*"
  System::Call 'kernel32::FindFirstFileW(w R5, p R6) p .R1 ?e'
  Pop $R7
  ${If} $R1 = ${OBS_INVALID_HANDLE}
    ; Even an empty folder lists "." and "..", so any failure means it could not be read
    StrCpy $R1 ""
    StrCpy $R4 "$R0"
    Goto obs_find_done
  ${EndIf}

  ${Do}
    ; dwFileAttributes, then ten DWORDs of times, sizes and reserved fields, then cFileName
    System::Call '*$R6(i, i, i, i, i, i, i, i, i, i, i, &w260 .R2)'
    ${If} $R2 != "."
    ${AndIf} $R2 != ".."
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
    System::Call 'kernel32::FindNextFileW(p R1, p R6) i .R5 ?e'
    Pop $R7
    !ifdef OBS_TEST_FORCE_FINDNEXT_ERROR
      ; Test builds only (scripts/test-installer-safety.ps1): make every FindNext fail
      StrCpy $R5 0
      StrCpy $R7 ${OBS_TEST_FORCE_FINDNEXT_ERROR}
    !endif
    ${If} $R5 = 0
      ${If} $R7 <> ${OBS_ERROR_NO_MORE_FILES}
        StrCpy $R4 "$R0"
      ${EndIf}
      ${ExitDo}
    ${EndIf}
  ${Loop}

  obs_find_done:
  ${If} $R1 != ""
    System::Call 'kernel32::FindClose(p R1)'
  ${EndIf}
  ${If} $R6 <> 0
    System::Free $R6
  ${EndIf}
  StrCpy $R0 $R4
  Pop $R7
  Pop $R6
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

; Upgrade detection: 1 when an installer is replacing this version, 0 for a normal uninstall.
;
; NSIS never runs an uninstaller's code where it was started unless it was given
; `_?=<folder>`: without it the stub copies itself to %TEMP%\~nsu<N>.tmp\ and runs that copy
; with `_?=<install folder>` (Source/exehead/Main.c). The only thing that starts it in place
; with `_?=` is an installer replacing this version (the Tauri reinstall page: "Uninstall before
; installing" on an upgrade or downgrade, "Uninstall" on a reinstall). NSIS removes the `_?=`
; part from $CMDLINE before any script code runs, in both cases, so the command line cannot
; tell them apart; where the code runs from can.
;
;   1. $EXEDIR and $INSTDIR are the same folder (compared after GetFullPathName and
;      GetLongPathName, without a trailing backslash, ignoring case), or resolve to the same
;      folder through junctions (GetFinalPathNameByHandle)            -> 1, in place
;   2. otherwise, $EXEDIR is NSIS's own copy folder: %TEMP%\~nsu<N>.tmp  -> 0, normal uninstall
;   3. anything else                                                    -> 1
;
; Rule 3 fails safe: an uninstall that cannot be recognised as a normal one is treated as a
; replacement, so app data is kept and the delete box is not offered.
!macro OBS_UPGRADE_DETECT_FUNCTION

; Stack in: path. Stack out: full, long-name form without a trailing backslash.
Function un.ObsNormalisePath
  Exch $R0
  Push $R1
  Push $R2
  System::Call 'kernel32::GetFullPathNameW(w R0, i ${NSIS_MAX_STRLEN}, w .R1, p 0) i .R2'
  ${If} $R2 > 0
  ${AndIf} $R2 < ${NSIS_MAX_STRLEN}
    StrCpy $R0 $R1
  ${EndIf}
  System::Call 'kernel32::GetLongPathNameW(w R0, w .R1, i ${NSIS_MAX_STRLEN}) i .R2'
  ${If} $R2 > 0
  ${AndIf} $R2 < ${NSIS_MAX_STRLEN}
    StrCpy $R0 $R1
  ${EndIf}
  StrLen $R2 $R0
  ${If} $R2 > 3
    StrCpy $R1 $R0 1 -1
    ${If} $R1 == "\"
      StrCpy $R0 $R0 -1
    ${EndIf}
  ${EndIf}
  Pop $R2
  Pop $R1
  Exch $R0
FunctionEnd

; Stack in: folder. Stack out: the folder with every junction and link resolved, or "".
Function un.ObsFinalPath
  Exch $R0
  Push $R1
  Push $R2
  Push $R3
  ; FILE_SHARE_READ|WRITE|DELETE, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS (needed for folders)
  System::Call 'kernel32::CreateFileW(w R0, i 0, i 7, p 0, i 3, i 0x02000000, p 0) p .R1'
  StrCpy $R3 ""
  ${If} $R1 <> -1
  ${AndIf} $R1 <> 0
    System::Call 'kernel32::GetFinalPathNameByHandleW(p R1, w .R2, i ${NSIS_MAX_STRLEN}, i 0) i .R0'
    System::Call 'kernel32::CloseHandle(p R1)'
    ${If} $R0 > 0
    ${AndIf} $R0 < ${NSIS_MAX_STRLEN}
      StrCpy $R3 $R2
      StrCpy $R0 $R3 8
      ${If} $R0 == "\\?\UNC\"
        StrCpy $R3 $R3 "" 8
        StrCpy $R3 "\\$R3"
      ${Else}
        StrCpy $R0 $R3 4
        ${If} $R0 == "\\?\"
          StrCpy $R3 $R3 "" 4
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
  StrCpy $R0 $R3
  Pop $R3
  Pop $R2
  Pop $R1
  Exch $R0
FunctionEnd

; Stack out: 1 (an installer is replacing this version) or 0 (normal uninstall).
Function un.ObsIsInPlaceUninstall
  Push $R0 ; result
  Push $R1 ; $EXEDIR, normalised
  Push $R2 ; $INSTDIR, normalised
  Push $R3 ; scratch
  Push $R4 ; scratch

  StrCpy $R0 1
  Push $EXEDIR
  Call un.ObsNormalisePath
  Pop $R1
  Push $INSTDIR
  Call un.ObsNormalisePath
  Pop $R2
  ${If} $R1 == $R2
    Goto obs_inplace_done
  ${EndIf}

  Push $R1
  Call un.ObsFinalPath
  Pop $R3
  Push $R2
  Call un.ObsFinalPath
  Pop $R4
  ${If} $R3 != ""
  ${AndIf} $R3 == $R4
    Goto obs_inplace_done
  ${EndIf}

  ; NSIS's copy: <TEMP>\~nsu<N>.tmp
  ${GetParent} $R1 $R3
  ${GetFileName} $R1 $R4
  Push $R3
  Call un.ObsNormalisePath
  Pop $R3
  Push $TEMP
  Call un.ObsNormalisePath
  Pop $R2
  ${If} $R3 == $R2
    StrCpy $R3 $R4 4
    StrCpy $R4 $R4 "" -4
    ${If} $R3 == "~nsu"
    ${AndIf} $R4 == ".tmp"
      StrCpy $R0 0
    ${EndIf}
  ${EndIf}

  obs_inplace_done:
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Exch $R0
FunctionEnd
!macroend
!endif ; OBS_DATA_SAFETY_INCLUDED
