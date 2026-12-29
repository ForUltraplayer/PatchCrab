; @file hooks.nsh
; @brief Tauri의 설치 틀에 더하는 처리: 설치 폴더, 실행 중인 작업 확인, 터미널에서 쓰는 명령(PATH), 자료 삭제
;
; 틀은 @tauri-apps/cli 2.13의 installer.nsi를 기준으로 확인했다. 판을 올리면 아래의 이름이 남아 있는지 다시 확인한다.
;   NSIS_HOOK_PREFINISHPAGE, CheckIfAppIsRunning, GetPreviousInstallLocation, $PreviousInstallDir, MAINBINARYNAME, $PassiveMode, $UpdateMode, $DeleteAppDataCheckboxState
; PATH는 여기에서 읽거나 쓰지 않는다. NSIS의 문자열에는 길이 제한이 있어 긴 PATH가 잘릴 수 있으므로 CLI가 바꾼다.

; 이름을 바꿀 때는 docs/releasing.md의 목록을 따른다.
!define CLI_NAME "pcrab"
!define DATA_FOLDER "PatchCrab"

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
      ${OrIf} $PassiveMode = 1
        ; 누를 사람이 없으므로 창을 남기지 않고 오류로 끝낸다. `Abort`는 멈춘 화면에서 닫기를 기다린다.
        !insertmacro WriteErrorToConsole "$(stillWorking)$\n"
        SetErrorLevel 2
        Quit
      ${EndIf}
      MessageBox MB_ICONEXCLAMATION|MB_OK "$(stillWorking)"
      Abort "$(stillWorking)"
    ${EndIf}
  ${EndIf}
!macroend

; 폴더가 사용자 PATH에 있을 때만 뺀다. PATH를 읽지 못하면 없는 것으로 보고 그대로 둔다.
; `installer-path`의 종료 코드는 crates/patchcrab-cli/src/user_path.rs에 있다(0: 있음 또는 바꿈, 3: 없음 또는 바꿀 것 없음).
!macro RemoveFromPath folder
  nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" installer-path has "${folder}"'
  Pop $0
  ${If} $0 == 0
    nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" installer-path remove "${folder}"'
    Pop $0
  ${Else}
    StrCpy $0 3
  ${EndIf}
!macroend

; 새로 여는 터미널이 바뀐 PATH를 쓰게 한다.
; `SendMessage /TIMEOUT`은 응답하지 않는 창마다 그 시간을 다 기다린다. 2(SMTO_ABORTIFHUNG)를 주면 멈춘 창을 건너뛴다.
!macro TellPathChanged
  System::Call 'user32::SendMessageTimeoutW(p ${HWND_BROADCAST}, i ${WM_SETTINGCHANGE}, p 0, w "Environment", i 2, i 1000, p 0)'
!macroend

; 제품 이름과 설치 방식이 정해진 뒤이고 언어를 넣기 전이라, 페이지와 함수를 여기에 둔다.
!macro NSIS_HOOK_PREFINISHPAGE
  !insertmacro Text stillWorking "${PRODUCTNAME} is updating or uninstalling an app. Wait until it finishes, then try again." "${PRODUCTNAME}에서 프로그램을 업데이트하거나 삭제하는 중입니다. 끝난 뒤 다시 실행하세요." "${PRODUCTNAME} がアプリを更新または削除しています。終わってからもう一度実行してください。"
  !insertmacro Text scheduleLeft "The scheduled update check may still be there. Look for $\"${PRODUCTNAME} update check$\" in Task Scheduler." "정기 확인 예약이 남아 있을 수 있습니다. 작업 스케줄러에서 $\"${PRODUCTNAME} update check$\"를 확인하세요." "定期確認のスケジュールが残っている可能性があります。タスク スケジューラで「${PRODUCTNAME} update check」を確認してください。"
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
  Var PathChanged
  Var PreviousBin

  Function PrepareInstall
    !insertmacro LeaveDataFolder
    ; 화면 없이 진행하면 같은 버전을 먼저 제거하는데, 거기에서 멈추면 틀이 메시지 창을 띄운다.
    ${If} $PassiveMode = 1
      !insertmacro StopWhileWorking
    ${EndIf}
    ; 이전 버전을 먼저 지우고 설치하면 PATH의 항목과 제거 정보가 없어지므로 지금 읽어 둔다.
    StrCpy $PathWanted 0
    StrCpy $PreviousBin ""
    Call GetPreviousInstallLocation
    ${If} $PreviousInstallDir != ""
      StrCpy $PreviousBin "$PreviousInstallDir\bin"
    ${EndIf}
    ${If} ${FileExists} "$PreviousBin\${CLI_NAME}.exe"
      nsExec::Exec '"$PreviousBin\${CLI_NAME}.exe" installer-path has'
      Pop $0
      ${If} $0 == 0
        StrCpy $PathWanted 1
      ${EndIf}
    ${EndIf}
  FunctionEnd

  ; `$PathWanted`에 맞게 PATH를 바꾼다. 바꿀 것이 없으면 쓰지도 알리지도 않는다.
  Function ApplyPath
    StrCpy $PathChanged 0
    StrCpy $1 0
    ; 이전과 다른 폴더에 설치했으면 이전 폴더의 명령이 먼저 실행되지 않게 뺀다.
    ${If} $PreviousBin != ""
    ${AndIf} $PreviousBin != "$INSTDIR\bin"
      !insertmacro RemoveFromPath "$PreviousBin"
      ${If} $0 == 0
        StrCpy $PathChanged 1
      ${ElseIf} $0 != 3
        StrCpy $1 1
      ${EndIf}
    ${EndIf}
    ${If} $PathWanted = 1
      nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" installer-path add'
      Pop $0
    ${Else}
      !insertmacro RemoveFromPath "$INSTDIR\bin"
    ${EndIf}
    ${If} $0 == 0
      StrCpy $PathChanged 1
    ${ElseIf} $0 != 3
      StrCpy $1 1
    ${EndIf}
    ${If} $PathChanged = 1
      !insertmacro TellPathChanged
    ${EndIf}
    ${If} $1 = 1
    ${AndIf} $PassiveMode <> 1
      MessageBox MB_ICONEXCLAMATION|MB_OK "$(pathFailed)"
    ${EndIf}
  FunctionEnd

  Function PathPage
    ; 이전 설치를 찾지 못했어도 이 폴더가 이미 PATH에 있으면 선택한 것으로 표시한다.
    nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" installer-path has'
    Pop $0
    ${If} $0 == 0
      StrCpy $PathWanted 1
    ${EndIf}
    ; 화면 없이 진행하면 전에 고른 값을 그대로 쓴다.
    ${If} $PassiveMode = 1
      Call ApplyPath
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
      StrCpy $PathWanted 1
    ${Else}
      StrCpy $PathWanted 0
    ${EndIf}
    Call ApplyPath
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
  ; 틀은 이 처리를 마친 뒤에 앱이 실행 중인지 확인한다. 거기에서 멈추면 앱은 남고 PATH만 바뀌므로 먼저 확인한다.
  !insertmacro StopWhileWorking
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  !insertmacro CheckIfAppIsRunning "$INSTDIR\bin\${CLI_NAME}.exe" "${PRODUCTNAME} CLI"
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $PassiveMode <> 1
  ${AndIfNot} ${Silent}
    MessageBox MB_ICONEXCLAMATION|MB_YESNO|MB_DEFBUTTON2 "$(deleteData)" IDYES +2
    StrCpy $DeleteAppDataCheckboxState 0
  ${EndIf}
  ${If} $UpdateMode <> 1
    !insertmacro RemoveFromPath "$INSTDIR\bin"
    ${If} $0 == 0
      !insertmacro TellPathChanged
    ${EndIf}
    ; 정해진 간격으로 확인하는 예약을 켰으면 지운다. 켜지 않았으면 아무것도 바꾸지 않는다.
    ; 종료 코드는 crates/patchcrab-cli/src/background.rs에 있다(0: 없앰, 1: 예약은 없앴지만 설정이 손상됨, 20: 남았거나 확인하지 못함).
    ; 남은 예약은 앱이 없으면 아무것도 하지 않으므로 제거는 계속한다. 실행하지 못했으면 `error`나 `timeout`이 온다.
    nsExec::Exec '"$INSTDIR\bin\${CLI_NAME}.exe" background off'
    Pop $0
    ${If} $0 != 0
    ${AndIf} $0 != 1
      DetailPrint "$(scheduleLeft) ($0)"
      ${If} ${Silent}
        !insertmacro WriteErrorToConsole "$(scheduleLeft) ($0)$\n"
      ${ElseIf} $PassiveMode <> 1
        MessageBox MB_ICONEXCLAMATION|MB_OK "$(scheduleLeft)"
      ${EndIf}
    ${EndIf}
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
