; Self-extracting installer of the Windows host tools, built by packaging/win.sh
; (`make win`), which defines VERSION, BIN_DIR, DEMO_DIR, ROOT and
; OUT.
;
; The target is the e200 toolchain's own folder. Everything here is added beside
; the toolchain, and the uninstaller names each file it removes: neither may
; ever delete a folder with something else in it.
;
; Silent install: setup.exe /S [/D=C:\some\folder]

Unicode true
SetCompressor /SOLID lzma
; Large enough to find the tools again inside xcp-gui.exe.
SetCompressorDictSize 64
!include MUI2.nsh

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\xcp-tools"

Name "XCP Tools ${VERSION}"
OutFile "${OUT}"
InstallDir "C:\e200-toolchain"
; Folders below C:\ are writable without elevation by default.
RequestExecutionLevel user

VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "XCP Tools"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey FileDescription "XCP Tools installer"
VIAddVersionKey LegalCopyright "MIT License"

!define MUI_FINISHPAGE_RUN "$INSTDIR\bin\xcp-gui.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start XCP Tools"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Install"
  ClearErrors
  SetOutPath "$INSTDIR\bin"
  File "${BIN_DIR}\xcp-a2l.exe"
  File "${BIN_DIR}\xcp-client.exe"
  File "${BIN_DIR}\xcp-gui.exe"
  File "${BIN_DIR}\xcp_demo_c.exe"
  File "${BIN_DIR}\xcp-demo-rust.exe"
  SetOutPath "$INSTDIR\share\xcp-tools"
  File "${ROOT}\LICENSE"
  SetOutPath "$INSTDIR\share\xcp-tools\examples"
  File "${ROOT}\client\xcp-client\examples\open-and-connect.toml"
  File "${ROOT}\client\xcp-client\examples\record-60s.toml"
  File "${ROOT}\client\xcp-client\examples\simulator-headless.toml"
  File "${DEMO_DIR}\server-c.toml"
  File "${DEMO_DIR}\server-rust.toml"
  SetOutPath "$INSTDIR\share\xcp-tools\a2l"
  File "${DEMO_DIR}\xcp_demo_c.a2l"
  File "${DEMO_DIR}\xcp-demo-rust.a2l"
  WriteUninstaller "$INSTDIR\share\xcp-tools\uninstall.exe"
  IfErrors 0 +3
    SetErrorLevel 2
    Abort "Could not write to $INSTDIR. Close the XCP tools, check the folder's permissions and try again."

  SetOutPath "$INSTDIR\bin"
  CreateShortcut "$SMPROGRAMS\XCP Tools.lnk" "$INSTDIR\bin\xcp-gui.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "XCP Tools"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\bin\xcp-gui.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\share\xcp-tools\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\share\xcp-tools\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  ; The uninstaller sits in share\xcp-tools; go up to the install folder.
  GetFullPathName $0 "$INSTDIR\..\.."
  SetOutPath "$TEMP"
  Delete "$0\bin\xcp-a2l.exe"
  Delete "$0\bin\xcp-client.exe"
  Delete "$0\bin\xcp-gui.exe"
  Delete "$0\bin\xcp_demo_c.exe"
  Delete "$0\bin\xcp-demo-rust.exe"
  Delete "$0\share\xcp-tools\a2l\xcp_demo_c.a2l"
  Delete "$0\share\xcp-tools\a2l\xcp-demo-rust.a2l"
  Delete "$0\share\xcp-tools\examples\server-c.toml"
  Delete "$0\share\xcp-tools\examples\server-rust.toml"
  Delete "$0\share\xcp-tools\examples\open-and-connect.toml"
  Delete "$0\share\xcp-tools\examples\record-60s.toml"
  Delete "$0\share\xcp-tools\examples\simulator-headless.toml"
  Delete "$0\share\xcp-tools\LICENSE"
  Delete "$0\share\xcp-tools\uninstall.exe"
  ; RMDir without /r removes a folder only when it is empty.
  RMDir "$0\share\xcp-tools\a2l"
  RMDir "$0\share\xcp-tools\examples"
  RMDir "$0\share\xcp-tools"
  RMDir "$0\share"
  RMDir "$0\bin"
  RMDir "$0"
  Delete "$SMPROGRAMS\XCP Tools.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
