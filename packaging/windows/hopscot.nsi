Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "x64.nsh"

!define APP_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Hopscot"
!define CLI_KEY "Software\Microsoft\Windows\CurrentVersion\App Paths\hopscot.exe"
!define MUI_ICON "..\..\resources\hopscot.ico"
!define MUI_UNICON "..\..\resources\hopscot.ico"

Name "Hopscot"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Hopscot"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Hopscot"
VIAddVersionKey "FileDescription" "Hopscot Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Hopscot and lan-mouse contributors"

!define MUI_FINISHPAGE_RUN "$INSTDIR\hopscot-ui.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open Hopscot"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!macro StopInstalledProcesses
    IfFileExists "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" 0 done
    nsExec::ExecToStack `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$$ErrorActionPreference = 'Stop'; $$root=Join-Path $$env:LOCALAPPDATA 'Programs\Hopscot'; foreach ($$name in 'hopscot-ui','hopscot') { Get-Process -Name $$name -ErrorAction SilentlyContinue | Where-Object { $$_.Path -eq (Join-Path $$root ($$name+'.exe')) } | ForEach-Object { Stop-Process -Id $$_.Id -Force; Wait-Process -Id $$_.Id -Timeout 5 -ErrorAction SilentlyContinue } }; exit 0"`
    Pop $0
    Pop $1
    StrCmp $0 0 done
    MessageBox MB_ICONSTOP|MB_OK "Close Hopscot and its daemon, then run setup again." /SD IDOK
    SetErrorLevel 1
    Abort
    done:
!macroend

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_ICONSTOP|MB_OK "This Hopscot installer requires 64-bit Windows." /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    SetRegView 64
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Hopscot"
FunctionEnd

Function un.onInit
    SetRegView 64
FunctionEnd

Section "Hopscot"
    !insertmacro StopInstalledProcesses
    SetShellVarContext current
    SetOutPath "$INSTDIR"
    File /oname=hopscot.exe "${DAEMON}"
    File /oname=hopscot-ui.exe "${GUI}"
    File "..\..\LICENSE"
    File "..\..\README.md"
    Delete "$INSTDIR\install-windows.ps1"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateShortcut "$SMPROGRAMS\Hopscot.lnk" "$INSTDIR\hopscot-ui.exe"
    IfFileExists "$DESKTOP\Hopscot.lnk" 0 +2
    CreateShortcut "$DESKTOP\Hopscot.lnk" "$INSTDIR\hopscot-ui.exe"

    WriteRegStr HKCU "${APP_KEY}" "DisplayName" "Hopscot"
    WriteRegStr HKCU "${APP_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${APP_KEY}" "Publisher" "Hopscot contributors"
    WriteRegStr HKCU "${APP_KEY}" "DisplayIcon" "$INSTDIR\hopscot-ui.exe,0"
    WriteRegStr HKCU "${APP_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${APP_KEY}" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
    WriteRegStr HKCU "${APP_KEY}" "QuietUninstallString" '$\"$INSTDIR\Uninstall.exe$\" /S'
    WriteRegDWORD HKCU "${APP_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${APP_KEY}" "NoRepair" 1
    WriteRegStr HKCU "${CLI_KEY}" "" "$INSTDIR\hopscot.exe"
SectionEnd

Section "Uninstall"
    !insertmacro StopInstalledProcesses
    SetShellVarContext current
    Delete "$SMPROGRAMS\Hopscot.lnk"
    Delete "$DESKTOP\Hopscot.lnk"
    Delete "$INSTDIR\hopscot.exe"
    Delete "$INSTDIR\hopscot-ui.exe"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${CLI_KEY}"
    DeleteRegKey HKCU "${APP_KEY}"
SectionEnd
