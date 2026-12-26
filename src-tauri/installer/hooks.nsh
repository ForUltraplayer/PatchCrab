; @file hooks.nsh
; @brief Tauri의 설치 틀에 더하는 처리: 설치 폴더, 실행 중인 작업 확인, 터미널에서 쓰는 명령(PATH), 자료 삭제
;
; 틀은 @tauri-apps/cli 2.13의 installer.nsi를 기준으로 확인했다. 판을 올리면 아래의 이름이 남아 있는지 다시 확인한다.
;   NSIS_HOOK_PREFINISHPAGE, CheckIfAppIsRunning, $PassiveMode, $UpdateMode, $DeleteAppDataCheckboxState
; PATH는 여기에서 읽거나 쓰지 않는다. NSIS의 문자열에는 길이 제한이 있어 긴 PATH가 잘릴 수 있으므로 CLI가 바꾼다.

; 이름을 바꿀 때는 docs/releasing.md의 목록을 따른다.
!define CLI_NAME "appkeep"
!define DATA_FOLDER "AppKeep"

!macro Text name english korean japanese
  LangString ${name} 1033 "${english}"
  LangString ${name} 1042 "${korean}"
  LangString ${name} 1041 "${japanese}"
!macroend

; Tauri는 현재 사용자용으로 설치하면 `%LOCALAPPDATA%\<제품 이름>`에 넣는다. 기록과 백업을 두는 폴더와 같으므로
; Windows가 현재 사용자용 프로그램에 쓰는 `Programs` 폴더로 바꾼다.
!macro LeaveDataFolder
  ${If} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}"
  ${OrIf} $INSTDIR == "$LOCALAPPDATA\${DATA_FOLDER}"
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCTNAME}"
  ${EndIf}
!macroend

; 다른 프로그램을 업데이트하거나 삭제하는 중에 끝내면 그 프로그램이 망가질 수 있다.
; 실행 중에는 앱과 CLI가 `run.lock` 전체를 잠그므로 한 바이트를 잠가 보면 알 수 있다.
!macro StopWhileWorking
  System::Call 'kernel32::CreateFileW(w "$LOCALAPPDATA\${DATA_FOLDER}\run.lock", i 0x80000000, i 7, p 0, i 3, i 0, p 0) p .r0'
  ${If} $0 <> -1
    System::Call 'kernel32::LockFile(p r0, i 0, i 0, i 1, i 0) i .r1'
    System::Call 'kernel32::CloseHandle(p r0)'
    ${If} $1 = 0
      ${If} ${Silent}
        !insertmacro WriteErrorToConsole "$(stillWorking)$\n"
      ${Else}
        MessageBox MB_ICONEXCLAMATION|MB_OK "$(stillWorking)"
      ${EndIf}
      Abort "$(stillWorking)"
    ${EndIf}
  ${EndIf}
!macroend

; 제품 이름과 설치 방식이 정해진 뒤이고 언어를 넣기 전이라, 페이지와 함수를 여기에 둔다.
!macro NSIS_HOOK_PREFINISHPAGE
  !insertmacro Text stillWorking "${PRODUCTNAME} is updating or uninstalling an app. Wait until it finishes, then try again." "${PRODUCTNAME}에서 프로그램을 업데이트하거나 삭제하는 중입니다. 끝난 뒤 다시 실행하세요." "${PRODUCTNAME} がアプリを更新または削除しています。終わってからもう一度実行してください。"
  !insertmacro Text pathTitle "Command line" "터미널에서 쓰는 명령" "コマンドライン"
  !insertmacro Text pathSubtitle "Choose whether to change PATH." "PATH를 바꿀지 선택합니다." "PATH を変更するかどうかを選択します。"
  !insertmacro Text pathInstalled "The ${CLI_NAME} command for terminals and AI agents is installed here:" "터미널과 AI 에이전트에서 쓰는 ${CLI_NAME} 명령을 아래 위치에 설치했습니다." "ターミナルや AI エージェントで使う ${CLI_NAME} コマンドを次の場所にインストールしました。"
  !insertmacro Text pathAdd "Add this folder to my PATH" "이 폴더를 내 PATH에 추가" "このフォルダーを自分の PATH に追加"
  !insertmacro Text pathHint "With this you can type ${CLI_NAME} in any new terminal. If you leave it off, PATH isn't changed. To change this later, run the installer again." "추가하면 새로 여는 터미널에서 ${CLI_NAME}만 입력해 실행할 수 있습니다. 선택하지 않으면 PATH를 바꾸지 않습니다. 나중에 바꾸려면 설치 파일을 다시 실행하세요." "追加すると、新しく開くターミナルで ${CLI_NAME} と入力するだけで実行できます。選択しなければ PATH は変更しません。後で変更するには、インストーラーをもう一度実行してください。"
  !insertmacro Text pathFailed "PATH couldn't be changed. ${PRODUCTNAME} itself is installed." "PATH를 바꾸지 못했습니다. ${PRODUCTNAME} 앱은 설치되었습니다." "PATH を変更できませんでした。${PRODUCTNAME} 自体はインストールされています。"
  !insertmacro Text deleteData "Delete the settings, history and backups too?$\n$\nBackups are needed to roll back portable apps you updated. This can't be undone." "설정, 기록, 백업도 지울까요?$\n$\n백업을 지우면 업데이트한 무설치 프로그램을 이전 버전으로 되돌릴 수 없습니다. 지운 자료는 복구할 수 없습니다." "設定、履歴、バックアップも削除しますか?$\n$\nバックアップを削除すると、更新したポータブルアプリを以前のバージョンに戻せなくなります。この操作は元に戻せません。"

  !define MUI_CUSTOMFUNCTION_GUIINIT PrepareInstall
  Page custom PathPage PathPageLeave

  Var PathWanted
  Var PathCheckbox

  Function PrepareInstall
    !insertmacro LeaveDataFolder
    ; 이전 버전을 먼저 지우고 설치해도 전에 고른 값을 이어받는다.
    StrCpy $PathWanted 0
    ${If} ${FileExists} "$INSTDIR\bin\${CLI_NAME}.exe"
      nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" installer-path has'
      Pop $0
      ${If} $0 == 0
        StrCpy $PathWanted 1
      ${EndIf}
    ${EndIf}
  FunctionEnd

  Function PathPage
    ${If} $PassiveMode = 1
      Abort
    ${EndIf}
    !insertmacro MUI_HEADER_TEXT "$(pathTitle)" "$(pathSubtitle)"
    nsDialogs::Create 1018
    Pop $0
    ${NSD_CreateLabel} 0 0 100% 24u "$(pathInstalled)"
    Pop $0
    ${NSD_CreateText} 0 26u 100% 12u "$INSTDIR\bin"
    Pop $0
    SendMessage $0 ${EM_SETREADONLY} 1 0
    ${NSD_CreateCheckbox} 0 48u 100% 12u "$(pathAdd)"
    Pop $PathCheckbox
    ${If} $PathWanted = 1
      ${NSD_Check} $PathCheckbox
    ${EndIf}
    ${NSD_CreateLabel} 0 66u 100% 40u "$(pathHint)"
    Pop $0
    ; 설치는 이미 끝나 앞 단계로 돌아갈 수 없다.
    GetDlgItem $0 $HWNDPARENT 3
    EnableWindow $0 0
    nsDialogs::Show
  FunctionEnd

  Function PathPageLeave
    ${NSD_GetState} $PathCheckbox $0
    ${If} $0 = ${BST_CHECKED}
      nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" installer-path add'
    ${Else}
      nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" installer-path remove'
    ${EndIf}
    Pop $0
    ${If} $0 == 0
      SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
    ${Else}
      MessageBox MB_ICONEXCLAMATION|MB_OK "$(pathFailed)"
    ${EndIf}
  FunctionEnd
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; 창 없이 설치하면 PrepareInstall을 부르지 않고, 위치를 고르는 화면에서 자료 폴더를 고를 수도 있다.
  !insertmacro LeaveDataFolder
  SetOutPath $INSTDIR
  ; 틀이 먼저 만든 폴더. 비어 있을 때만 지워진다.
  RMDir "$LOCALAPPDATA\${PRODUCTNAME}"
  !insertmacro StopWhileWorking
  !insertmacro CheckIfAppIsRunning "$INSTDIR\bin\${CLI_NAME}.exe" "${PRODUCTNAME} CLI"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro StopWhileWorking
  !insertmacro CheckIfAppIsRunning "$INSTDIR\bin\${CLI_NAME}.exe" "${PRODUCTNAME} CLI"
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $PassiveMode <> 1
  ${AndIfNot} ${Silent}
    MessageBox MB_ICONEXCLAMATION|MB_YESNO|MB_DEFBUTTON2 "$(deleteData)" IDYES +2
    StrCpy $DeleteAppDataCheckboxState 0
  ${EndIf}
  ${If} $UpdateMode <> 1
    nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" installer-path remove'
    Pop $0
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; 틀은 WebView2의 자료만 지운다. 설정, 기록, 백업은 여기에서 지운다.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    RMDir /r "$APPDATA\${DATA_FOLDER}"
    RMDir /r "$LOCALAPPDATA\${DATA_FOLDER}"
  ${EndIf}
!macroend
