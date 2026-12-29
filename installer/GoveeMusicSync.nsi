; NSIS Modern UI installer script for Govee H6178 Music Sync
; Built cleanly on Linux via `makensis installer/GoveeMusicSync.nsi`

!include "MUI2.nsh"

!define APP_NAME "Music Sync for Govee H6178 (Unofficial)"
!define APP_EXE "GoveeMusicSync.exe"
!define APP_VERSION "3.1.1"
!define APP_PUBLISHER "Custom Build"
!define INSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\GoveeMusicSync"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "..\dist\GoveeMusicSync-Setup.exe"
Unicode True

; Per-user install so no administrator / UAC prompt is needed
InstallDir "$LOCALAPPDATA\Programs\GoveeMusicSync"
InstallDirRegKey HKCU "${INSTALL_KEY}" "InstallLocation"
RequestExecutionLevel user

SetCompressor /SOLID lzma

; Icons & Modern UI styling
!define MUI_ICON "..\assets\app_icon.ico"
!define MUI_UNICON "..\assets\app_icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME} now"

; Wizard pages
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

; Uninstaller pages
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "Govee H6178 Music Sync (required)" SecMain
    SectionIn RO
    SetOutPath "$INSTDIR"

    File "..\target\x86_64-pc-windows-gnu\release\${APP_EXE}"
    File "..\assets\app_icon.ico"
    File "..\README.md"

    ; Create uninstaller
    WriteUninstaller "$INSTDIR\Uninstall.exe"

    ; Start Menu shortcuts
    CreateDirectory "$SMPROGRAMS\${APP_NAME}"
    CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\app_icon.ico"
    CreateShortcut "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk" "$INSTDIR\Uninstall.exe" "" "$INSTDIR\app_icon.ico"

    ; Desktop shortcut
    CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\app_icon.ico"

    ; Register in Windows Installed Apps / Add or Remove Programs
    WriteRegStr HKCU "${INSTALL_KEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr HKCU "${INSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "${INSTALL_KEY}" "Publisher" "${APP_PUBLISHER}"
    WriteRegStr HKCU "${INSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${INSTALL_KEY}" "DisplayIcon" "$INSTDIR\app_icon.ico"
    WriteRegStr HKCU "${INSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKCU "${INSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${INSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
    Delete "$INSTDIR\${APP_EXE}"
    Delete "$INSTDIR\app_icon.ico"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"

    Delete "$DESKTOP\${APP_NAME}.lnk"
    Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
    Delete "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk"
    RMDir "$SMPROGRAMS\${APP_NAME}"

    DeleteRegKey HKCU "${INSTALL_KEY}"
SectionEnd
