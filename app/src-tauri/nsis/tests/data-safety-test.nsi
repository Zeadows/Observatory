; Headless test harness for ../data-safety.nsh. Built and run only by
; scripts/test-installer-safety.ps1, always silently and only against folders that script
; creates under %TEMP%. It is not part of the Observatory installer.
;
;   test.exe /MODE=remove /TARGET=<folder> /LEAF=<name> /OUT=<result file>
;       runs ObsRemoveDataFolder and writes "<status>|<detail>"
;   test.exe /MODE=uninstaller /OUT=<folder>
;       writes <folder>\uninstall.exe
;   uninstall.exe /S /OUT=<result file> [_?=<folder>]
;       writes "<in place 0 or 1>|<$EXEDIR>|<$INSTDIR>|<$CMDLINE>"

Unicode true
Target x86-unicode
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall silent
Name "Observatory data-safety test"
OutFile "${OUTFILE}"
InstallDir "$TEMP\observatory-data-safety-test-unused"

!include LogicLib.nsh
!include FileFunc.nsh
!include "${OBS_NSIS_DIR}\data-safety.nsh"

!insertmacro OBS_DATA_SAFETY_FUNCTIONS ""
!insertmacro OBS_UPGRADE_DETECT_FUNCTION

Var Mode
Var Target
Var Leaf
Var Out
Var Status
Var Detail
Var Handle

Section
  ${GetParameters} $R9
  ${GetOptions} $R9 "/MODE=" $Mode
  ${GetOptions} $R9 "/OUT=" $Out
  ${If} $Mode == "remove"
    ${GetOptions} $R9 "/TARGET=" $Target
    ${GetOptions} $R9 "/LEAF=" $Leaf
    Push $Leaf
    Push $Target
    Call ObsRemoveDataFolder
    Pop $Status
    Pop $Detail
    FileOpen $Handle $Out w
    FileWriteUTF16LE $Handle "$Status|$Detail"
    FileClose $Handle
  ${ElseIf} $Mode == "uninstaller"
    WriteUninstaller "$Out\uninstall.exe"
  ${Else}
    SetErrorLevel 3
  ${EndIf}
SectionEnd

Section Uninstall
  ${GetParameters} $R9
  ${GetOptions} $R9 "/OUT=" $Out
  Call un.ObsIsInPlaceUninstall
  Pop $Status
  FileOpen $Handle $Out w
  FileWriteUTF16LE $Handle "$Status|$EXEDIR|$INSTDIR|$CMDLINE"
  FileClose $Handle
SectionEnd
