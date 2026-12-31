Unicode true
Name "Agent Harness Desktop"
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor /SOLID lzma
CRCCheck force
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Agent Harness Desktop"
Icon "..\src-tauri\icons\icon.ico"
UninstallIcon "..\src-tauri\icons\icon.ico"
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
!include "Sections.nsh"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Agent Harness Desktop"
VIAddVersionKey "FileDescription" "Agent Harness Desktop current-user setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT License. See LICENSE and THIRD-PARTY-NOTICES.txt."
!define MUI_WELCOMEPAGE_TEXT "Setup installs Agent Harness Desktop for your account with its own shortcuts and local profile. It leaves other editions in place and does not transfer their settings. Quit Agent Harness Desktop from its tray menu before repair or upgrade."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var operation
Var desktopChoice
Var loginChoice
!macro Execute action location
  ClearErrors
  SetOutPath "$PLUGINSDIR"
  File "/oname=Lifecycle.exe" "${HELPER}"
  IfErrors failed
!ifdef RECEIPT_VERIFIER
  File "/oname=Verify.exe" "${RECEIPT_VERIFIER}"
  IfErrors failed
!endif
  nsExec::ExecToStack '"$PLUGINSDIR\Lifecycle.exe" "${action}" "${location}" "$desktopChoice" "$loginChoice"'
  Pop $0
  Pop $1
  DetailPrint "$1"
  StrCmp $0 "0" done
  StrCmp $0 "77" interrupted
  MessageBox MB_ICONSTOP "Agent Harness Desktop setup stopped. $1" /SD IDOK
  SetErrorLevel 2
  Abort
  interrupted:
  SetErrorLevel 77
  Abort
  failed:
  MessageBox MB_ICONSTOP "Setup could not prepare temporary files. Check free space and try again." /SD IDOK
  SetErrorLevel 2
  Abort
  done:
!macroend

Section "Agent Harness Desktop (current user)" Base
  SectionIn RO
SectionEnd
Section /o "Desktop shortcut" Desktop
  StrCpy $desktopChoice "yes"
SectionEnd
Section /o "Start in the tray at Windows sign-in" Login
  StrCpy $loginChoice "yes"
SectionEnd
Section -Apply
  InitPluginsDir
  ClearErrors
  SetOutPath "$PLUGINSDIR"
  File "/oname=Image.bin" "${IMAGE}"
  IfErrors failed
  File "/oname=LICENSE" "${LICENSEFILE}"
  IfErrors failed
  File "/oname=THIRD-PARTY-NOTICES.txt" "${NOTICESFILE}"
  IfErrors failed
  WriteUninstaller "$PLUGINSDIR\Remove.bin"
  IfErrors failed
  !insertmacro Execute "$operation" "current"
SectionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Agent Harness Desktop needs Windows x64." /SD IDOK
    Abort
  ${EndIf}
  StrCpy $operation "install"
  StrCpy $desktopChoice "no"
  StrCpy $loginChoice "no"
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/DESKTOP" $1
  ${IfNot} ${Errors}
    !insertmacro SelectSection ${Desktop}
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/STARTUP" $1
  ${IfNot} ${Errors}
    !insertmacro SelectSection ${Login}
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/ROLLBACK" $1
  ${IfNot} ${Errors}
    StrCpy $operation "rollback"
  ${EndIf}
  ClearErrors
  ${GetOptions} $0 "/RECOVER" $1
  ${IfNot} ${Errors}
    StrCpy $operation "recover"
  ${EndIf}
FunctionEnd

Section "Uninstall"
  InitPluginsDir
  !insertmacro Execute "remove" "$INSTDIR"
SectionEnd
