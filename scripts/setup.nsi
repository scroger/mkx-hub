; Build from the portable package. No elevation or writes to the game directory.
Unicode true
RequestExecutionLevel user
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!define PRODUCT "MKX Hub"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\MKXHub"
!define APP_DIR "$LOCALAPPDATA\${PRODUCT}\app"
Name "${PRODUCT} ${VERSION}"
OutFile "..\dist\MKX-Hub-v${VERSION}-Setup.exe"
InstallDir "${APP_DIR}"
SetCompressor /SOLID lzma
SetCompressorDictSize 16
!define MUI_ICON "..\app\launcher.ico"
!define MUI_UNICON "..\app\launcher.ico"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "$(Welcome)"
!define MUI_WELCOMEPAGE_TEXT "$(Description)"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\MKX-Hub.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(Launch)"
!define MUI_FINISHPAGE_TEXT "$(Ready)"
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "$(KeepData)"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Russian"

LangString Welcome ${LANG_ENGLISH} "Install MKX Hub"
LangString Welcome ${LANG_RUSSIAN} "Установка MKX Hub"
LangString Description ${LANG_ENGLISH} "MKX Hub will be installed for this Windows account. Open it from the Start menu.$\r$\n$\r$\nInstallation folder$\r$\n$INSTDIR$\r$\n$\r$\nYou can connect the game when you open the hub. Your match history and replays are kept separately."
LangString Description ${LANG_RUSSIAN} "MKX Hub будет установлен для текущего пользователя Windows. Открыть хаб можно из меню «Пуск».$\r$\n$\r$\nПапка установки$\r$\n$INSTDIR$\r$\n$\r$\nПодключить игру можно при запуске хаба. История матчей и повторы хранятся отдельно."
LangString Launch ${LANG_ENGLISH} "Open MKX Hub"
LangString Launch ${LANG_RUSSIAN} "Открыть MKX Hub"
LangString KeepData ${LANG_ENGLISH} "Remove MKX Hub from this computer? The hub will disconnect from the game. Your history, replays and settings will be kept."
LangString KeepData ${LANG_RUSSIAN} "Удалить MKX Hub с компьютера? Хаб отключится от игры. История матчей, повторы и настройки сохранятся."
LangString InUse ${LANG_ENGLISH} "Close MKX and exit MKX Hub from the system tray. Then try again."
LangString InUse ${LANG_RUSSIAN} "Закройте MKX и выйдите из хаба через значок рядом с часами. Затем повторите попытку."
LangString Occupied ${LANG_ENGLISH} "The installation folder or Start menu shortcut already exists. Update from the hub or uninstall the previous version first. Your files have not been replaced."
LangString Occupied ${LANG_RUSSIAN} "Папка установки или ярлык в меню «Пуск» уже существует. Обновите хаб из приложения или удалите прежнюю версию. Файлы не заменены."
LangString Failed ${LANG_ENGLISH} "Installation failed. Check free space and access to $INSTDIR."
LangString Failed ${LANG_RUSSIAN} "Не удалось установить хаб. Проверьте свободное место и доступ к папке $INSTDIR."

LangString Ready ${LANG_ENGLISH} "Open MKX Hub from the Start menu.$\r$\n$\r$\nFor quick access, right-click the MKX Hub icon on the taskbar while the app is running and select Pin to taskbar."
LangString Ready ${LANG_RUSSIAN} "Откройте MKX Hub из меню «Пуск».$\r$\n$\r$\nДля быстрого доступа запустите хаб, нажмите правой кнопкой на его значок на панели задач и выберите «Закрепить на панели задач»."

Function .onInit
  SetShellVarContext current
  StrCpy $INSTDIR "${APP_DIR}"
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "MKX Hub requires 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

!macro RemoveFiles
  Delete "$INSTDIR\MKX-Hub.exe"
  Delete "$INSTDIR\MKX-Hub.asi"
  Delete "$INSTDIR\Ultimate-ASI-Loader.bin"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD-PARTY.txt"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\README.ru.md"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
!macroend

!macro HubPair
  File "..\dist\MKX-Hub-v${VERSION}\MKX-Hub.exe"
  File "..\dist\MKX-Hub-v${VERSION}\MKX-Hub.asi"
!macroend

Section "MKX Hub"
  ; Only the hub's verified staging copy uses this reserved filename.
  ; No /D path, registration, uninstaller or shortcut in this mode.
  StrCmp $EXEFILE "MKX-Hub.stage.exe" 0 normal
  IfSilent 0 stage_failed
  IfFileExists "$EXEDIR\MKX-Hub.exe" stage_failed
  IfFileExists "$EXEDIR\MKX-Hub.asi" stage_failed
  ClearErrors
  SetOutPath "$EXEDIR"
  IfErrors stage_failed
  SetOverwrite off
  !insertmacro HubPair
  IfErrors stage_failed
  SetErrorLevel 0
  Goto done
stage_failed:
  SetErrorLevel 5
  Abort
normal:
  SetRegView 64
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  StrCmp $0 "" 0 occupied
  IfFileExists "$SMPROGRAMS\${PRODUCT}.lnk" occupied
  IfFileExists "$INSTDIR\*.*" occupied
  ClearErrors
  CreateDirectory "$LOCALAPPDATA\${PRODUCT}"
  System::Call 'kernel32::CreateDirectoryW(w "$INSTDIR", p 0) i .r0'
  StrCmp $0 0 nofolder
  SetOutPath "$INSTDIR"
  SetOverwrite off
  !insertmacro HubPair
  File "..\dist\MKX-Hub-v${VERSION}\Ultimate-ASI-Loader.bin"
  File "..\dist\MKX-Hub-v${VERSION}\LICENSE"
  File "..\dist\MKX-Hub-v${VERSION}\THIRD-PARTY.txt"
  File "..\dist\MKX-Hub-v${VERSION}\README.md"
  File "..\dist\MKX-Hub-v${VERSION}\README.ru.md"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  IfErrors failed
  CreateShortcut "$SMPROGRAMS\${PRODUCT}.lnk" "$INSTDIR\MKX-Hub.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\MKX-Hub.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  IfErrors failed
  Goto done
nofolder:
  MessageBox MB_ICONSTOP|MB_OK "$(Failed)" /SD IDOK
  SetErrorLevel 3
  Abort
occupied:
  MessageBox MB_ICONEXCLAMATION|MB_OK "$(Occupied)" /SD IDOK
  SetErrorLevel 2
  Abort
failed:
  SetOutPath "$TEMP"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  Delete "$SMPROGRAMS\${PRODUCT}.lnk"
  !insertmacro RemoveFiles
  MessageBox MB_ICONSTOP|MB_OK "$(Failed)" /SD IDOK
  SetErrorLevel 3
  Abort
done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  StrCmp $INSTDIR "${APP_DIR}" 0 busy
  StrCmp $0 $INSTDIR 0 busy
  SetOutPath "$TEMP"
  ClearErrors
  ExecWait '"$INSTDIR\MKX-Hub.exe" --prepare-uninstall' $1
  IfErrors busy
  StrCmp $1 0 0 busy
  !insertmacro RemoveFiles
  Delete "$SMPROGRAMS\${PRODUCT}.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  Goto removed
busy:
  MessageBox MB_ICONEXCLAMATION|MB_OK "$(InUse)" /SD IDOK
  SetErrorLevel 4
  Abort
removed:
SectionEnd
