# AppKeep

Windows 환경에서 GitHub 릴리스로 직접 설치한 프로그램, 무설치(포터블) 프로그램, winget 패키지, npm · uv 전역 도구의 새 버전을 한 목록에서 조회하고 사용자가 선택한 항목만 안전하게 업데이트하는 데스크톱 도구와 CLI

## 1. 기술 구성 및 대안 검토

| 구분 | 선택 | 선택 이유 | 검토한 대안 및 미채택 사유 |
|---|---|---|---|
| 앱 구조 | Cargo 워크스페이스 (`appkeep-core`, `appkeep-cli`, `src-tauri`) | 핵심 판정 로직 단일화, 화면·CLI 동일 판정 보장 | 화면/CLI 로직 분리(판정 불일치 위험) |
| 데스크톱 셸 | Tauri v2 | 기존 개인 도구 스택 일치, 낮은 배포 크기, WebView2 기반 | Electron(번들·메모리 큼), egui/D2D(게임 오버레이 전용, 텍스트·한글·표 접근성 불리), WinUI 3(웹 UI·기존 생태계 재사용 불가) |
| 화면 | React 19 · TypeScript · Vite · Tailwind CSS v4 | 기존 개인 도구 스택 일치, 로컬 번들만으로 오프라인 실행 | 외부 CDN 의존 방식(오프라인·캐시 없음 환경 실패) |
| 글꼴·아이콘 | Pretendard 서브셋 woff2(로컬 포함) · lucide-react | 외부 폰트 요청 0건, 한글·숫자 가독성 확보 | 시스템 기본 글꼴(환경별 자폭·줄 맞춤 편차) |
| winget 조회 | `winget list --details --output-locale en-US` 구조화 파싱 | 추가 모듈 설치 불필요, 한글 이름·긴 이름 컬럼 잘림 방지, 형식 변경 시 오류 감지 | 고정 폭 표 파싱(한글 출력 잘림), `Microsoft.WinGet.Client`(미설치, 자동 설치 금지), WinGet COM API(아웃오브프로세스 WinRT 바인딩 복잡도 높음) |

## 2. 디자인 참고 출처

| 자료 | 출처 | 조회일/커밋 | 채택 요소 | 미채택 요소 |
|---|---|---|---|---|
| Linear 분석 문서 | https://github.com/VoltAgent/awesome-design-md/blob/main/design-md/linear.app/DESIGN.md | 2026-12-25 (`990a5dcc995de6690a4af28ad65c2cad0b2eb475`) | 촘촘한 2단 목록, 얇은 구분선, 단일 강조색, 표면 밝기 단계 | 마케팅용 큰 글자·96px 여백, 로고·고유 색상 |
| Raycast 분석 문서 | https://github.com/VoltAgent/awesome-design-md/blob/main/design-md/raycast/DESIGN.md | 2026-12-25 (`990a5dcc995de6690a4af28ad65c2cad0b2eb475`) | 키보드 중심 조작, 검색창 중심 상단 구성, 단축키 안내 | 어두운 테마 전용 구성, 로고·고유 장식 |
| Pretendard 글꼴 | `LICENSES/Pretendard-OFL.txt` (SIL OFL 1.1) | 2026-12-25 | Light · Regular · SemiBold 서브셋 로컬 번들 | 외부 웹폰트 요청 |

- Linear와 Raycast 문서는 제3자가 공개 웹사이트를 분석한 참고 자료이며 공식 디자인 시스템이 아님

## 3. 기능 범위 (1~2단계)

| 영역 | 제공 기능 |
|---|---|
| 프로그램 탐지 | HKLM 64/32비트 · HKCU 제거 목록, winget 전체/업그레이드 목록, `%LOCALAPPDATA%\Programs` 및 사용자 지정 무설치 폴더, npm 전역 폴더, uv 도구 폴더 |
| npm · uv 도구 (5차) | 전역으로 설치한 도구의 이름 · 설치 버전 · 최신 버전 · 배포 날짜를 같은 목록에 표시함. 앱은 이 도구를 업데이트하지 않고, 정확한 버전을 적은 업데이트 명령을 복사할 수 있게 함. npm 공개 저장소나 PyPI가 아닌 곳에서 설치한 도구는 버전을 비교하지 않고 출처를 표시함 |
| 보안 수정 표시 (5차) | 받을 수 있는 업데이트로 해결되는 확인된 취약점이 있는 프로그램에만 목록에 `보안 수정`을 표시하고 `업데이트 있음` 안에서 위에 둠. 상세에는 이유와 접어 둔 근거(식별 번호, 심각도, 버전 범위, 수정 버전, 자료, 확인 시각, 원문 링크)를 표시함. 자료와 한계는 6장에 적음 |
| 출처 연결 | 설치 정보 URL · 소유자 URL 해석 · NTFS `Zone.Identifier` · Downloads 아카이브 출처 정확 대조, 이름만 비슷한 저장소는 후보 제시만 수행, 수동 연결/변경/해제 |
| 저장소 변경 추적 | GitHub 301/302 리다이렉트 추적, 소유자 변경(`owner_changed`) · 이름 변경(`repo_renamed`) 화면·CLI 표시 |
| 버전 비교 | `v1.2.3`, `v.3.5.2`, `release-5.3.2`, 4자리 버전, 사전 릴리스(기본 제외), 비교 불가 시 `needs_check` 분류, winget+GitHub 단일 행 병합 |
| 분류 체계 | 확인 필요(`needs_check`) · 추적하지 않음(`untracked`) 분리 | 버전 비교 불가 · 확인 실패 · 유력 후보(`strong_match`) 보유 항목만 `needs_check`에 남기고, 게임 · 드라이버 · 런타임 · Windows 구성 요소 · 출처 미연결 항목은 `untracked`로 분리(사용자 연결 시 일반 추적 목록 이동) |
| 중복 제거 | 숨김 업데이트 백업 폴더 제외 · 동일 이름 구분 표시 | `%LOCALAPPDATA%\Programs` 안의 `.` 시작 폴더 · 숨김 속성 · `previous`/`backup`/`runtime` 등 하위 백업 폴더를 제외하고, 서로 다른 설치본이 같은 이름을 가지면 범위 · 폴더 기반 `disambiguator`로 구분 표시 |
| 저장소 한꺼번에 찾기 | 첫 실행 안내 · 일괄 검색 · 선택 연결 검토 | 추적하지 않는 프로그램 중 게임 · 드라이버 · 런타임 · Windows 구성 요소를 뺀 대상을 사용자 클릭 시에만 검색함(프로그램 이름이 GitHub 검색에 전송됨을 명시). 검색 API 한도 대기 · 취소 · 부분 저장 후 재개를 지원함. 검토 화면은 유력 후보만 모아 비교하며 체크한 항목만 연결함 |
| 후보 제시 | 유력 후보 판정 강화 · 약한 후보 분리 | 보관되지 않고 릴리스가 있는 정확 일치 저장소 중 (고유 게시자 일치 · 게시자 일치+설치 버전 일치 · 게시자 일치+별 100 이상 · 설치 버전 이력 일치+별 20 이상)만 `strong_match=true`로 올림. 별 100 미만이라도 게시자가 소유자와 같으면 유력으로 판정하고, 이름만 같은 유명 저장소는 유력으로 올리지 않음. 게시자 직접 소유자 조회(Core REST API)로 저스타 본인 저장소도 탐색함 |
| 형식 오류 방지 | `winget` 출력 형식이 변경되면 빈 목록이나 최신으로 오인하지 않고 `winget_error` · `needs_check` · CLI 종료 코드 `20`으로 보고 |
| 선택 업데이트 (2단계) | 사용자가 고르고 확인한 항목만 실행 (`winget`은 계획 `--version` 고정 및 공식 `returnCodes.md` 코드 분류, GitHub 설치 파일은 `ShellExecuteExW` 표시 실행 + `Zone.Identifier` 유지 + 미분류 비0 코드는 취소/실패 안내, 무설치 프로그램은 여유 공간 확인 백업 + 교체 전 목록 저장 + 기존 설정 파일 보존 + 실패 시 실제 변경분만 복원 및 복원 실패 경로 안내) |
| 검증 · 보호 (2단계) | 캐시 형식 버전(`format_version: 2`)으로 자산 누락 구형 캐시 재조회, 설치 형식(MSI/EXE) 자동 일치 및 교차 경고, 비실행 `.zip`/0개 파일/설치 버전 이하 자산 차단, GitHub `digest` / 체크섬 파일 SHA-256 검증(불일치 시 삭제), ZIP 해제 후 주 실행 파일 Authenticode 서명자 비교, 경로 탈출/심볼릭 링크/압축 폭탄 차단, 실행 중 미강제종료, 전체 화면 알림, `덮어쓰지 않음` 보호, 직접 수정 경고 |
| 기록 · 되돌리기 · 보관함 (2단계) | 실행 결과 사후 버전 재조회, `block_code` 기반 종료 코드 판정, 손상된 `history.json` 이름 변경 보존 및 기록 실패 분리 경고, 되돌리기 시 실행 중·경로 일치 검사 및 실패 복구, 앱별 최신 백업 보호 및 백업 루트 내부 검증 정리, 미매칭 다운로드 압축 파일(`다운로드 보관함`, 기본 꺼짐) |
| 출처 기록 · 후보 구분 (4차) | 검색 실행 시 Downloads와 사용자 탐색 폴더에서 `Zone.Identifier`가 남은 `exe`, `msi`, `msix`, `zip`, `7z`의 파일명·크기·SHA-256·정리된 주소(사용자 정보·쿼리·조각 제거)·저장소·최초 발견일·압축 내부 실행 파일 이름을 `origin-records.json`에 저장함(원본 삭제 후에도 유지, 크기·수정 시각 동일 시 재해싱 생략, 상시 감시 없음). 기록으로 찾은 저장소는 후보로만 표시하고 사용자가 확정한 연결만 업데이트에 사용함 |
| 상세 출처 · 출처 모름 · 메모 · 직접 등록 (4차) | 상세 출처 칸에 받은 곳과 근거, 서명한 회사(만든 곳을 확인하는 정보; `valid`/`unsigned`/`unchecked` 구분), 설치 날짜, 최초 발견일, 외부 소개 원문(`untrusted: true`), GitHub 마지막 릴리스 날짜와 보관(`archived`) 여부를 표시함. 출처 모름 묶음은 미연결 항목에서 게임·드라이버·시스템 구성 요소·숨김 항목을 빼고 제외 개수와 기준을 펼쳐 보이며 서명 없음→확인하지 못함→서명 있음 순서로 정렬함. 프로그램별 한 줄 메모(200자 이하, 검색 포함)와 실행 파일·폴더 드래그 앤 드롭 직접 등록/해제(파일 미이동·미실행·미삭제)를 지원함 |
| 화면 보안 | 릴리스 노트와 외부 소개는 HTML·스크립트·링크를 실행하지 않고 평문으로만 표시함, 링크는 `https://` 주소만 기본 브라우저로 엶 |

- 체크섬(SHA-256) 검증은 파일 손상이나 전송 중 변조를 잡을 뿐, 제작자 계정이 탈취되거나 악성 릴리스 자체가 올라온 경우를 막지 못함

## 4. 빌드 및 실행 방법

### 준비 및 빌드

- Rust 1.85+ (edition 2024), Node.js 20+, Windows WebView2 런타임이 필요함
- 빌드 출력 경로를 분리하고 스레드를 제한하려면 아래 명령을 순서대로 실행함

```powershell
$env:CARGO_BUILD_JOBS = "12"
$env:CARGO_TARGET_DIR = "E:\build-cache\appkeep"
npm install --no-audit --no-fund
npm run build
cargo build --workspace
```

- 설치 없이 직접 실행할 릴리스 빌드는 아래 명령으로 만듦

```powershell
cargo build --release -p appkeep-cli
cargo build --release -p appkeep-desktop --features tauri/custom-protocol
```

- 자동 테스트를 실행하려면 아래 명령을 사용함

```powershell
cargo test --workspace
```

### 데스크톱 앱 실행

- 위 릴리스 빌드 완료 뒤 아래 명령으로 실행함

```powershell
& "E:\build-cache\appkeep\release\appkeep-desktop.exe"
```

- 첫 실행 시 화면이 비어 있으면 상단 `새로 확인` 버튼을 눌러 설치 목록과 GitHub 릴리스를 조회함
- `업데이트 있음` 또는 `새로 나옴` 항목을 체크하면 목록 아래에 실행 막대가 나타나며, 확인 화면에서 방식·파일·검증·되돌리기 여부를 점검한 뒤 실행함
- npm과 uv로 설치한 도구만 보려면 목록 위의 `npm · uv` 탭을 누름. 새 버전이 있는 도구를 선택하면 상세에 업데이트 명령이 나오며, `명령 복사`를 누른 뒤 터미널에 붙여 넣어 실행함. 실행한 뒤 `새로 확인`을 누르면 바뀐 버전이 표시됨
- `보안 수정`이 붙은 프로그램을 선택하면 상세 맨 위에 이유가 나오며, `근거`를 펼쳐 취약점 번호와 원문을 확인함
- 자동 업데이트·예약 실행·상시 실행 기능은 제공하지 않음
- 화면 단축키는 `↑`/`↓`(목록 이동), `/`(검색창 이동), `Enter`(릴리스 페이지 열기 또는 좁은 창 상세 이동), `Esc`(검색 초기화 또는 상세 닫기)임

## 5. CLI 사용법 (AI 에이전트용)

- 모든 명령의 표준 출력(stdout)에는 결과만, 진행·경고·오류는 표준 오류(stderr)에 출력함
- 모든 명령이 `--json` 옵션을 지원하며 출력 최상위에 `schema_version: "2.0"`을 포함함
- `schema_version` 변경 이력
  - `1.0` → `1.1`: `untracked` 상태 값, `summary.untracked`, 후보 메타 필드(`owner`, `latest_release_date`, `strong_match`) 추가
  - `1.1` → `1.2`: 일괄 검색 메타(`suggest_checked_at`, `suggest_eligible`, `disambiguator`, `latest_release_tag`, `publisher_matched`, `version_matched`, `summary.suggest_*`) 추가
  - `1.2` → `2.0`: 2단계 자산·보호·보관함 메타(`release.assets`, `protected`, `modified_warning`, `download_archives`, 설정 `protected`/`show_download_archives`/`backup_max_*`) 추가(기존 1.x JSON 하위 호환 유지)
  - `2.0`에 추가한 필드(버전 번호와 기존 필드의 뜻은 그대로임): 도구 정보(`package`), 보안 정보(`security`), 상태 사유 코드(`status_code`), 도구 목록 조회 실패(`tool_scan_errors`), `summary.known_exploited`, `summary.vulnerable`, 그리고 `management` · `sources` · `origin.kind`의 `npm` · `uv` 값. npm · uv 도구는 `status_reason`이 빈 문자열이고 `status_code`로 사유를 전달함
- 같은 프로그램은 실행할 때마다 동일한 안정적 `id`를 유지함
- 외부 릴리스 노트(`release.release_notes`)와 소개(`descriptions`)는 JSON에 `untrusted: true`와 경고 문구를 함께 담아 반환함
- 상태를 바꾸는 명령(`link`, `unlink`, `ignore`, `skip`, `protect`, `risk`, `note`, `origin-hide`, `register`, `unregister`, `dirs add/remove`)은 모두 `--dry-run`을 지원함
- `show` · `list` JSON에 출처 요약(`origin`), 서명(`signature`), 설치 날짜(`installed_at`), 최초 발견일(`first_seen_at`), 메모(`note`), 외부 소개(`descriptions`), 출처 후보(`origin_candidates`), 숨김(`origin_hidden`), 직접 등록(`manual_registered`), 보관 여부(`github.archived`)를 포함함
- 브라우저 다운로드 기록과 방문 기록은 읽지 않음
- `--source github` · `--source winget` 필터는 GitHub · winget 동시 관리(`both`) 항목을 포함함(`--source both`는 기존 호환 유지)
- npm · uv 도구에는 `update`를 실행할 수 없음. `show`의 `package.update_command`에 적힌 명령을 사용자가 직접 실행함
- `list --security`는 보안 정보가 있는 항목만 실제 공격에 쓰임, 취약함, 제작자가 적음, 확인 필요 순서로 표시함. `security.fixed_by_update`가 있으면 받을 수 있는 업데이트로 해결되는 취약점임
- 업데이트 위험 구분(`update_risk`): `easy`(편하게) · `one_by_one`(하나씩) · `when_needed`(필요할 때만) 3단계, 판정 이유, 주체(`auto` · `user`)를 `list` · `show` JSON에 포함하며 미분류 프로그램은 `one_by_one`("분류 정보 없음")으로 표시함
- 드라이브 루트(예: `C:\`)를 탐색 폴더에 추가하면 실제 시스템 경로(`Windows`, `Program Files`, `Program Files (x86)`, `ProgramData`, `Users`, `$Recycle.Bin`, `System Volume Information`)를 제외하며, 해당 경로 안의 하위 폴더를 직접 추가한 경우에는 탐색함
- 대화형 입력을 기다리지 않으며 아래 종료 코드로 결과를 구분함

### 종료 코드

| 코드 | 의미 |
|---|---|
| `0` | 정상 완료 (업데이트 없음 또는 조회/변경 성공) |
| `1` | 일반 오류 (입출력, 네트워크, 설정 오류) |
| `2` | 사용법 오류 (잘못된 인자/옵션) |
| `3` | 지정한 프로그램 ID 미존재 |
| `10` | 업데이트 있음 (`check` 또는 `list --outdated`에서 `outdated > 0`) |
| `11` | 사용자 확인 필요 (계획 불일치 · 안전 게이트 미충족 · 사용자 취소) |
| `12` | 재부팅 필요 (업데이트 적용 후 PC 재시작 필요) |
| `13` | 설치 버전이 취약한 프로그램 있음 (`list --security`에서만 사용, `10` · `20`보다 우선) |
| `20` | 일부 확인/업데이트 실패 (`10` · `11` · `12`보다 우선). `list --security`에서는 보안 자료 조회 실패 |

- 보안 자료 조회가 실패해도 `check`의 업데이트 확인은 계속하며 종료 코드를 바꾸지 않음. 실패한 자료 이름은 표준 오류에 출력함

### 명령 목록 및 실행 예시

- 아래 예시의 ID는 실제 스캔 결과의 `id` 값으로 바꾸어 실행함

```powershell
# 설치된 프로그램 전체 스캔 (네트워크 미호출)
appkeep scan --json

# GitHub 릴리스 및 winget 업그레이드 확인
appkeep check --json

# 특정 프로그램만 캐시 무시하고 재확인
appkeep check --id sample-app-1a2b3c4d --force --no-rescan --json

# 업데이트 있음 항목만 필터링 (전체 목록 미출력)
appkeep list --outdated --json

# 추적하지 않음(게임·출처 없는 항목) 필터링
appkeep list --untracked --json

# 출처 모름 묶음(게임·드라이버·시스템 구성 요소·숨김 제외, 서명 없음 우선 정렬) 필터링
appkeep list --unknown-origin --json

# 한 줄 메모(200자 이하) 저장 · 삭제 (검색 --query에 포함)
appkeep note sample-app-1a2b3c4d "영상 편집용 보조 도구" --dry-run --json
appkeep note sample-app-1a2b3c4d --clear --json

# 출처 모름 묶음에서만 숨김 · 되돌리기 (기존 ignore와 분리)
appkeep origin-hide sample-app-1a2b3c4d --dry-run --json
appkeep origin-hide sample-app-1a2b3c4d --undo --json

# 무설치 프로그램 직접 등록 · 해제 (파일 미이동·미실행·미삭제, 중복 시 기존 항목 반환)
appkeep register "C:\Portable\SampleApp\SampleApp.exe" --dry-run --json
appkeep register "C:\Portable\SampleApp" --repo owner/repo --json
appkeep unregister sample-app-1a2b3c4d --dry-run --json

# 출처·위험 구분·검색어·개수 제한 필터링
appkeep list --source github --json
appkeep list --risk when-needed --json
appkeep list --source both --query overlay --limit 10 --json

# npm · uv 전역 도구 필터링
appkeep list --source npm --json
appkeep list --source uv --outdated --json

# 보안 정보가 있는 항목 필터링 (취약한 항목이 있으면 종료 코드 13)
appkeep list --security --json
appkeep list --security --outdated --json

# 상세 정보(버전, 위험 구분, 출처 근거, 소유자 변경, 릴리스 노트 원문) 조회
appkeep show sample-app-1a2b3c4d --json

# 업데이트 위험 구분 직접 변경 · 자동 판정 복원
appkeep risk sample-app-1a2b3c4d when-needed --dry-run --json
appkeep risk sample-app-1a2b3c4d when-needed --json
appkeep risk sample-app-1a2b3c4d --reset --json

# 미연결 프로그램의 GitHub 저장소 후보 검색 (자동 연결 없음)
appkeep suggest sample-app-1a2b3c4d --json

# 검색 대상 미연결 프로그램 일괄 검색 (게임·드라이버·런타임·Windows 구성 요소 제외, 부분 저장·재개 지원)
appkeep suggest --all --json
appkeep suggest --all --limit 10 --no-wait --json

# 저장소 수동 연결 미리 보기(--dry-run) 및 실제 저장
appkeep link sample-app-1a2b3c4d owner/repo --dry-run --json
appkeep link sample-app-1a2b3c4d owner/repo --json

# 저장소 연결 해제(자동 연결 억제), 무시, 특정 버전 건너뛰기
appkeep unlink sample-app-1a2b3c4d --dry-run --json
appkeep ignore sample-app-1a2b3c4d --json
appkeep ignore sample-app-1a2b3c4d --undo --json
appkeep skip sample-app-1a2b3c4d 2.0.0 --json
appkeep skip sample-app-1a2b3c4d --clear --json

# 무설치(포터블) 탐색 폴더 조회·추가·제거
appkeep dirs list --json
appkeep dirs add "C:\Tools" --dry-run --json

# 업데이트 계획 수립 (기본은 실행하지 않고 plan_id 발급, 전체 일괄 옵션 없음)
appkeep update sample-app-1a2b3c4d --json

# 계획 ID 대조 후 실제 실행 (진행 상황은 stderr 한 줄 JSON, 버전 불일치 확인은 --allow-version-mismatch)
appkeep update sample-app-1a2b3c4d --plan plan-0123456789ab --yes --progress-json --json

# 직접 수정한 프로그램 보호 · 해제 · 무설치 백업 되돌리기 · 기록 조회
appkeep protect sample-app-1a2b3c4d --dry-run --json
appkeep protect sample-app-1a2b3c4d --json
appkeep rollback sample-app-1a2b3c4d --dry-run --json
appkeep history --limit 20 --json
```

### 데이터 저장 위치

| 구분 | 기본 경로 | 테스트/격리 재정의 |
|---|---|---|
| 설정 (`config.json`) | `%APPDATA%\AppKeep` | `APPKEEP_DATA_DIR` |
| 인벤토리 (`inventory.json`) · 출처 기록 (`origin-records.json`) · 캐시 (`cache.json`) · 보안 자료와 npm · PyPI 조회 결과 (`security-cache.json`) · 아이콘 · 계획 (`plans/`) · 백업 (`backups/`) · 기록 (`history.json`) | `%LOCALAPPDATA%\AppKeep` | `APPKEEP_DATA_DIR` |

- GitHub 토큰은 실행할 때 `gh auth token`으로 받아 메모리에서만 사용하며 위 파일과 로그에 남기지 않음
- `gh` CLI가 없거나 로그인되지 않은 상태에서도 비인증 모드로 동작함

## 6. 보안 자료와 외부로 보내는 값

### 자료와 전송 값

| 대상 | 자료 | 보내는 값 | 판정 방법 |
|---|---|---|---|
| npm 도구 | npm 저장소의 보안 공지(`registry.npmjs.org`)와 최신 버전 | 도구 이름과 설치 버전(도구마다 따로 요청) | 설치 버전이 취약 범위에 들어가는지 비교 |
| uv 도구 | PyPI의 버전별 취약점 정보(`pypi.org`)와 최신 버전 | 도구 이름과 설치 버전(도구마다 따로 요청) | PyPI가 그 버전의 취약점으로 적은 항목 |
| GitHub 연결 프로그램 | 저장소의 보안 공지(`api.github.com`) | 저장소 이름 | 버전 범위를 정확히 해석한 경우에만 비교 |
| winget 프로그램 | CISA KEV 목록(`www.cisa.gov`)과 NVD(`services.nvd.nist.gov`) | CISA에는 없음, NVD에는 CVE 번호만 | `kev_map.rs` 표에 있는 제품만 NVD의 버전 범위와 비교 |
| 실제 공격 여부 | CISA KEV 목록 | 없음(전체 목록을 내려받아 PC에서 대조) | 위에서 확인한 취약점과 번호가 같을 때만 표시 |

- 설치 목록 전체를 한 번에 보내지 않음. 컴퓨터 이름, 사용자 이름, 설치 경로도 보내지 않음
- 자료는 `check`를 실행하거나 화면에서 `새로 확인`을 누를 때만 조회하고 24시간 보관함. 다시 조회하지 못하면 이전 자료와 그 시각을 표시함
- npm 설정에 다른 저장소가 지정된 도구와 git, 로컬 폴더, 파일 주소로 설치했다고 확인된 도구의 이름은 npm 저장소나 PyPI에 보내지 않음
- NVD는 키 없이 30초에 5회까지 허용하므로 한 번의 확인에서 5건까지 조회하고, 남은 번호는 다음 확인에서 이어서 조회함
- GitHub 호출은 릴리스 확인을 먼저 하고, 남은 호출이 10회 이하이면 보안 공지를 조회하지 않음

### 표시의 뜻

- 보안 정보와 업데이트 위험 구분(`편하게` · `하나씩` · `필요할 때만`)은 서로 영향을 주지 않는 별개의 값임. `필요할 때만`인 프로그램은 보안 수정이어도 `모두 선택`에 포함하지 않음
- 새 버전은 출시 후 3일 동안 `새로 나옴`에 둠. 실제 공격에 쓰였거나 심각도가 높음 이상인 취약점의 수정으로 확인되면 기다리지 않고 `업데이트 있음`에 표시함
- 제작자가 릴리스 노트에 보안 수정이라고 적은 것만으로는 `보안 수정`을 표시하거나 대기 기간을 줄이지 않음. 악성 릴리스도 그렇게 적을 수 있기 때문임
- 업데이트로 해결되지 않는 취약점, 해당 여부를 확인하지 못한 공지, 제작자가 적은 내용, 정보 없음은 상세에만 표시함

### 한계

- 보안 정보가 없다는 표시는 취약점이 없다는 뜻이 아님. 조회 대상이 아니거나, 조회했지만 자료가 없거나, 조회에 실패한 경우를 나누어 표시함
- 도구 자체의 취약점만 확인하고 도구가 함께 설치한 하위 패키지는 확인하지 않음
- winget 프로그램은 7-Zip, WinRAR, Notepad++, Git, WPS Office, TeamViewer, Chrome, Firefox, Thunderbird만 확인하며, KEV에 올라온 취약점만 대상임
- GitHub 보안 공지는 저장소마다 최근 100건만 읽음. 제작자가 자유롭게 적는 칸이라 범위를 해석하지 못하면 해당 여부 확인 필요로 표시함
- npm 보안 공지에는 CVE 번호가 없어, 실제 공격 여부는 KEV에 같은 GHSA 번호가 적힌 경우에만 확인됨
- npm은 git이나 압축 파일로 설치한 기록을 남기지 않음. 설치 버전이 npm 저장소에 없으면 출처가 다르다고 표시하지만, 이름과 버전이 모두 같으면 구분하지 못함

## 7. 라이선스

- 본 프로젝트는 MIT 라이선스(`LICENSE`)를 따름
- 포함된 Pretendard 글꼴의 라이선스는 `LICENSES/Pretendard-OFL.txt`에 수록되어 있음
