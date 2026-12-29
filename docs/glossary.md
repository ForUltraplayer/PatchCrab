# 용어집

화면과 CLI의 문구를 쓰거나 번역할 때 따르는 기준임

## 규칙

- 영어 화면 문구를 먼저 쓰고, 그다음 일본어, 마지막으로 한국어를 씀
- 사용자가 이미 아는 내용은 지움
- 제품을 변명하거나 보호하기만 하는 문구는 쓰지 않음
- 데이터 손실, 되돌릴 수 없는 동작, 확인되지 않은 파일, PC 밖으로 나가는 개인 정보, 바뀐 저장소 소유자에 관한 경고는 남김
- 같은 대상은 언어마다 아래의 한 가지 말로 표기함
- 제품 이름은 `locales/<언어>/shared.json`의 `app_name`에서만 정하고, 다른 문장에서는 `{app}`으로 씀
- 어떤 프로그램이나 업데이트도 "안전"하다고 읽히는 말로 표시하지 않음
- "정보 없음"은 자료가 없다는 뜻으로만 쓰고, 문제가 없다는 뜻으로 쓰지 않음
- "다운로드 파일"은 다운로드 폴더에 남은 실행 파일만 가리키고, 압축 파일은 "다운로드 압축 파일"로 씀
- "삭제됨"은 PC에서 없어진 것을 확인한 때만 쓰고, 판단할 근거가 모자라면 "확인하지 못함"으로 씀
- "취소"는 진행 중인 다운로드를 버리는 동작, "멈추기"는 지금 항목을 마친 뒤 다음 항목을 실행하지 않는 동작에만 씀
- "닫기"는 프로그램에 끝내도록 요청하는 동작, "강제 종료"는 대답을 기다리지 않고 끝내는 동작에만 씀
- 단추 이름으로는 창을 닫을 때 "닫기", 저장소 연결 · 직접 등록 · 삭제 창이나 강제 종료 확인처럼 하려던 동작을 그만둘 때 "취소"를 쓰며, 이 두 단추는 위 두 줄의 예외임
- "실패"는 실행했으나 되지 않은 항목에만 쓰고, 관리자 권한이 없어 시작하지 않은 항목은 "관리자 권한 필요"로 씀
- 이름을 바꿀 때 함께 고칠 곳은 [출시 절차](releasing.md#이름을-바꿀-때-고칠-곳)에 있음
- 화면 문구에는 CLI 옵션 이름을 쓰지 않고 화면에서 할 일을 적음
- 서비스에는 "닫기"를 쓰지 않고 "멈추기"와 "다시 켜기"를 씀
- "삭제"는 프로그램을 PC에서 없애는 동작에만 쓰고, 목록에서만 빼는 동작은 "등록 해제"로 씀
- 실패하면 프로그램 · 설정 · 저장하지 않은 내용을 잃는 경고에는 "없어질 수 있음"을 씀(영어 lost)
- 업데이트에 쓸 파일을 고르는 문구는 "받을 파일"이 아니라 "배포 파일"로 씀
- "설치 범위"는 누가 쓸 수 있게 설치했는지만 뜻하며, 설치하거나 실행할 때 필요한 권한은 "관리자 권한"으로 씀
- "진단 파일"은 제보에 붙이는 ZIP 파일, "문제 정보"는 복사해 붙이는 짧은 글, "로그"는 PC에 계속 남는 기록 파일에만 씀
- 저장소 소개, 릴리스 노트, 보안 공지 제목, winget 출력은 번역하지 않고 원문으로 표시함
- 영어와 일본어는 한국어 문장을 직역하지 않고 Windows 앱에서 쓰는 짧은 표현으로 씀

- 한국어 문구는 아래 말투를 따르고, 다른 문장이나 괄호 안에 끼워 넣는 조각 문구는 문장으로 늘리지 않음
- `{manager}` · `{app}`처럼 값이 바뀌는 자리 바로 뒤에는 받침에 따라 달라지는 조사(이/가, 은/는, 을/를)를 쓰지 않음

| 자리 | 한국어 말투 | 예 |
|---|---|---|
| 버튼 · 메뉴 | 짧은 명사형, 마침표 없음 | 이번만 제외 |
| 상태 표시 · 표의 값 | 명사형이나 짧은 ~됨 · ~음, 마침표 없음 | 확인 안 됨 |
| 안내 · 경고 · 오류 | ~합니다 · ~하세요 완결 문장, 마침표 있음 | 프로그램을 닫은 뒤 다시 확인하세요. |
| 진행 중 | ~하는 중... | 목록을 불러오는 중... |
| 완료 알림 | ~했습니다. | 메모를 저장했습니다. |

## 쓰지 않는 말

| 쓰지 않음 | 대신 쓰는 말 |
|---|---|
| 새로 확인 · 업데이트 구분 · 새로 나옴 | 업데이트 확인 · 업데이트 영향 · 최근 출시 |
| 덮어쓰지 않음 · 출처를 찾지 않음 | 덮어쓰기 방지 · 목록에서 숨기기 |
| 설치 버전 · 현재 버전 · 설치본 | 설치된 버전 · 설치된 프로그램 |
| 막힌 프로그램 · 사용자 범위 | 지금 업데이트할 수 없는 프로그램 · 현재 사용자용으로 설치한 |
| 인벤토리 · 캐시 · 포터블 · 재부팅 · 호출 한도 | 프로그램 목록 · 이전 확인 결과 · 무설치 · 다시 시작 · 요청 한도 |
| 유력 후보 · 별 수 · Downloads | 유력한 후보 · 스타 수 · 다운로드 폴더 |
| 단추(화면 문구) | 버튼 |
| 최소 경과일 · 추적하지 않음 · 영향 모름 | 새 버전 대기 기간 · 업데이트 출처 없음 · 영향 미분류 |
| 실행 전 추가 확인 · 받은 파일 | 업데이트 전 확인 · 다운로드 파일 |
| 다운로드 보관함 · 출처 찾기 제외 | 다운로드 압축 파일 · 목록에서 숨기기 |

- `확인 안 됨`(값을 모름), `확인하지 못함`(확인에 실패함), `자료 없음`(조회했으나 없음), `없음`은 서로 다른 상태이므로 합치지 않음

## 업데이트 영향

| JSON 값 | 한국어 | 영어 | 일본어 |
|---|---|---|---|
| `tier`: `easy` | 영향 작음 | Low impact | 影響 小 |
| `tier`: `one_by_one` | 영향 보통 | Medium impact | 影響 中 |
| `tier`: `when_needed` | 영향 큼 | High impact | 影響 大 |
| `tier`: `one_by_one`, `unclassified`: `true` | 영향 미분류 | Unclassified | 未分類 |

- 영향 미분류의 선택과 업데이트 동작은 영향 보통과 같음
- 영향 필터 단추에서는 앞의 "영향" 표시와 함께 짧은 이름을 씀: 작음 · 보통 · 큼 · 미분류, Low · Medium · High · Unclassified, 小 · 中 · 大 · 未分類

## 상태

| JSON 값 | 한국어 | 영어 | 일본어 |
|---|---|---|---|
| `outdated` | 업데이트 있음 | Update available | 更新あり |
| `recent` | 최근 출시 | Just released | リリース直後 |
| `needs_check` | 확인 필요 | Needs review | 要確認 |
| `up_to_date` | 최신 | Up to date | 最新 |
| `untracked` | 업데이트 출처 없음 | No update source | 更新元なし |
| `ignored` | 무시 | Ignored | 無視 |

- 새 버전은 있으나 PatchCrab에서 업데이트할 수 없는 항목에는 목록에서 "직접 업데이트 필요"를 함께 표시함

## 목록과 결과의 표시

| 한국어 | 영어 | 일본어 |
|---|---|---|
| 직접 업데이트 필요 | Update it yourself | 手動で更新 |
| 이전에 확인한 결과 | Earlier result | 前回の確認結果 |
| 기존 버전 먼저 지움 | Uninstalls first | 先に削除 |
| 기존 버전 먼저 지울 수 있음 | May uninstall first | 先に削除の可能性 |
| 관리자 권한 필요 | Needs administrator rights | 管理者権限が必要 |
| 서비스 확인 필요 | Check the service | サービスを要確認 |
| 주의할 프로그램 | apps with cautions | 注意が必要なアプリ |
| 바로 업데이트할 수 있는 프로그램 | apps ready to update | すぐに更新できるアプリ |
| 고정됨 | Pinned | 固定中 |
| 고정됨 — 보안 수정 있음 | Pinned — security fix available | 固定中 — セキュリティ修正あり |
| 고정한 버전과 다름 | Pin no longer matches | 固定したバージョンと不一致 |
| 이 PC용 배포 파일 없음 | No file for this PC | この PC 用の配布ファイルなし |

## 대상

| 한국어 | 영어 | 일본어 |
|---|---|---|
| 프로그램 | app | アプリ |
| 업데이트 | update | 更新 |
| 업데이트 영향 | Update impact | 更新の影響 |
| 설치된 버전 | installed version | 現在のバージョン |
| 저장소 | repository | リポジトリ |
| 미연결 | Not linked | 未リンク |
| 출처 | Source | 入手元 |
| 출처 모름 | Unknown source | 入手元不明 |
| 업데이트 출처 | Update source | 更新元 |
| 후보 | match | 候補 |
| 유력한 후보 | likely match | 有力候補 |
| 배포 파일 | release file | 配布ファイル |
| 전체 다운로드 | All downloads | 全体のダウンロード |
| 다운로드 크기 | Download size | ダウンロード合計 |
| 파일 없음 | Files missing | ファイルなし |
| 무설치 | portable | ポータブル |
| 백업 | backup | バックアップ |
| 기록 | History | 履歴 |
| 다운로드 압축 파일 | Downloaded archives | ダウンロード済みの圧縮ファイル |
| GitHub 둘러보기 | Browse GitHub | GitHub で探す |
| 링크로 설치(단추) · GitHub에서 설치(창 제목) | Install from link · Install from GitHub | リンクからインストール · GitHub からインストール |
| 인기 급상승 · 새 릴리스 · 인기 | Trending · New · Popular | 急上昇 · 新着 · 人気 |
| 분류 | Category | カテゴリ |
| 시험판 | prerelease | プレリリース |
| 이전 버전 | older version | 古いバージョン |
| 다운로드 파일 | Downloaded files | ダウンロード済みファイル |
| 설치 파일 | installer | インストーラー |
| 제거 프로그램 | uninstaller | アンインストーラー |
| 휴지통 | Recycle Bin | ごみ箱 |
| 자동 시작 등록 | startup entry | 自動起動の登録 |
| 비교할 패키지 | Package to compare | 比較するパッケージ |
| 설치된 프로그램과 일치 | Matches the installed app | インストール済みのアプリと一致 |
| 가려진 선택 | selected but hidden | 非表示の選択 |
| 직접 지정 | Set by you | 手動指定 |
| 업데이트 전 확인 · 확인 | Before you update · check | 更新前の確認 · 確認 |
| 새 버전 대기 기간 | Wait before updating | 新バージョンの待機期間 |
| 실행 파일의 버전 | version of the .exe file | 実行ファイルのバージョン |
| 설치 정보 | install record | インストール情報 |
| 기존 버전 처리 | Current version | 現在のバージョン |
| 설치 상태 | Install state | インストール状態 |
| 실행하지 않은 항목 | not started | 未実行 |
| 실행 환경 | runtime | 実行環境 |
| 설치 범위 | Install scope | インストール範囲 |
| 모든 사용자용 | all users | すべてのユーザー用 |
| 현재 사용자용 | the current user | 現在のユーザー用 |
| 관리자 권한 | administrator rights | 管理者権限 |
| 서비스 | service | サービス |
| 드라이버 | driver | ドライバー |
| 진단 파일 | diagnostics file | 診断ファイル |
| 문제 정보 | problem details | 問題の情報 |
| 로그 | log | ログ |

## Linux에서만 쓰는 말

| 한국어 | 영어 | 일본어 |
|---|---|---|
| 배포판 | distribution | ディストリビューション |
| 패키지 목록 | package lists | パッケージ一覧 |
| 받는 곳 | Comes from | 取得元 |
| 리비전 | revision | リビジョン |
| 보류 | on hold | 保留 |
| 함께 바뀌는 패키지 | other packages that change | 一緒に変更されるパッケージ |
| 휴지통 | Trash | ゴミ箱 |
| 자동 시작 항목 | autostart entry | 自動起動の項目 |
| 비밀번호 확인 창 | password prompt | パスワードの確認画面 |

- "패키지 목록"은 apt가 저장소에서 받아 둔 목록을 가리키고, PatchCrab이 찾은 프로그램은 "프로그램 목록"으로 씀
- "고정"은 PatchCrab에서 한 버전을 계속 쓰도록 정한 것에만 쓰고, "건너뛰기"는 특정 새 버전 하나만 넘기는 것에 씀
- "보류"는 apt와 snap의 설정으로 업데이트를 막은 상태에만 쓰고, PatchCrab의 설정은 "무시"와 "건너뛰기"로 씀
- Linux 문구에는 winget, Windows, 레지스트리, 관리자 확인 창을 쓰지 않음

## 동작

| 한국어 | 영어 | 일본어 |
|---|---|---|
| 업데이트 확인 | Check for updates | 更新を確認 |
| 선택한 프로그램 업데이트 | Review updates | 更新内容を確認 |
| 이 프로그램 업데이트 | Update this app | このアプリを更新 |
| 업데이트할 수 없는 n개 제외 | Leave out n unavailable apps | 更新できない n 件を除外 |
| 실행 중인 n개 제외 | Leave out n running apps | 実行中の n 件を除外 |
| 관리자 권한 필요 n개 제외 | Leave out n apps that need admin | 管理者権限が必要な n 件を除外 |
| 연결 | Link | リンク |
| 연결 해제 | Unlink | リンクを解除 |
| winget 다시 사용 | Use winget again | winget を再び使う |
| 이전 버전 삭제 | Uninstall old version | 古いバージョンをアンインストール |
| 직접 등록 | Add app | 手動登録 |
| 등록 해제 | Remove from list | 登録を解除 |
| 삭제 | Uninstall | アンインストール |
| 확정 | Confirm | 確定 |
| 모두 선택 | Select all | すべて選択 |
| 그만 기다리기 | Stop waiting | 待機をやめる |
| 건너뛰기 | Skip | スキップ |
| 되돌리기 | Roll back | 元に戻す |
| 덮어쓰기 방지 | Don't overwrite | 上書きしない |
| 덮어쓰기 방지 해제 | Allow overwriting | 上書きを許可 |
| 버전 고정 | Keep this version | バージョンを固定 |
| 고정 해제 | Unpin | 固定を解除 |
| 다른 버전 선택 | Choose another version | 別のバージョンを選ぶ |
| 변경 내용 확인 | Review change | 変更内容を確認 |
| 확인 후 설치 | Review and install | 確認してインストール |
| 새 목록 받기 | Get latest list | 最新の一覧を取得 |
| 목록에서 숨기기 | Hide from this list | この一覧から隠す |
| 닫고 업데이트에 포함 | Close and include in update | 閉じて更新に含める |
| 강제 종료 | Force close | 強制終了 |
| 다시 열기 | Reopen | 開き直す |
| 관리자 권한으로 이어서 하기 | Continue as administrator | 管理者権限で続ける |
| 이 항목까지만 | Stop after this one | このアプリで停止 |
| 다운로드 취소하고 멈추기 | Cancel download and stop | ダウンロードをキャンセルして停止 |
| 남은 n개 이어서 하기 | Continue with the remaining n | 残り n 件を続ける |
| 진단 파일 저장 | Save diagnostics | 診断ファイルを保存 |
| 문제 정보 복사 | Copy problem details | 問題の情報をコピー |
| GitHub에 제보하기 | Report on GitHub | GitHub で報告 |

## 보안

| 한국어 | 영어 | 일본어 |
|---|---|---|
| 보안 수정 | Security fix | セキュリティ修正 |
| 보안 공지 | security advisory | セキュリティアドバイザリ |
| 취약함 | Vulnerable | 脆弱性あり |
| 실제 공격에 악용됨 | Used in real attacks | 実際の攻撃で悪用 |
| 정보 없음 | No information | 情報なし |
| 심각도 | Severity | 深刻度 |
| 심각 · 높음 · 보통 · 낮음 | Critical · High · Medium · Low | 重大 · 高 · 中 · 低 |

## 언어 파일

| 파일 | 내용 |
|---|---|
| `locales/<언어>/shared.json` | 화면과 CLI가 함께 쓰는 문구, 핵심 코드의 코드별 문장(`core.*`) |
| `locales/<언어>/ui.json` | 화면 문구 |
| `locales/<언어>/cli.json` | CLI 문구와 도움말 |
| `locales/<언어>/linux.json` | Linux에서 다르게 적는 문구. 화면과 CLI에 함께 적용됨 |

- 같은 키가 `shared.json`과 다른 파일에 모두 있으면 `ui.json` 또는 `cli.json`의 값을 사용함
- Linux에서는 `linux.json`에 있는 키가 다른 파일의 값을 대신하므로, 다른 파일에 없는 키나 자리표시를 넣지 않음
- 개수에 따라 문장이 달라지면 `{"one": "...", "other": "..."}`로 쓰고, `count`가 아닌 값을 기준으로 하면 `by`에 그 이름을 적음
- 키를 추가하면 세 언어에 모두 넣은 뒤 `cargo test -p patchcrab-i18n`으로 누락 여부를 확인함
