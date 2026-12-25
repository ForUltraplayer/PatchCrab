# AppKeep

Windows 환경에서 GitHub 릴리스로 직접 설치한 프로그램, 무설치(포터블) 프로그램, winget 패키지의 새 버전을 한 목록에서 조회하는 읽기 전용 데스크톱 도구와 CLI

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

## 3. 기능 범위 (1단계 조회 전용)

| 영역 | 제공 기능 |
|---|---|
| 프로그램 탐지 | HKLM 64/32비트 · HKCU 제거 목록, winget 전체/업그레이드 목록, `%LOCALAPPDATA%\Programs` 및 사용자 지정 무설치 폴더 |
| 출처 연결 | 설치 정보 URL · 소유자 URL 해석 · NTFS `Zone.Identifier` · Downloads 아카이브 출처 정확 대조, 이름만 비슷한 저장소는 후보 제시만 수행, 수동 연결/변경/해제 |
| 저장소 변경 추적 | GitHub 301/302 리다이렉트 추적, 소유자 변경(`owner_changed`) · 이름 변경(`repo_renamed`) 화면·CLI 표시 |
| 버전 비교 | `v1.2.3`, `v.3.5.2`, `release-5.3.2`, 4자리 버전, 사전 릴리스(기본 제외), 비교 불가 시 `needs_check` 분류, winget+GitHub 단일 행 병합 |
| 보호 장치 | 최소 릴리스 경과일(기본 3일) 미만 `recent` 분리, 프로그램 무시, 특정 버전 건너뛰기, 1시간 캐시 · ETag 조건부 요청 · 한도 초과 시 마지막 확인 결과 유지, HTTPS 전용, `gh auth token` 메모리 전용 사용 |
| 형식 오류 방지 | `winget` 출력 형식이 변경되면 빈 목록이나 최신으로 오인하지 않고 `winget_error` · `needs_check` · CLI 종료 코드 `20`으로 보고 |
| 화면 보안 | 릴리스 노트는 HTML·스크립트를 실행하지 않고 텍스트로만 표시함, 링크는 `https://` 주소만 기본 브라우저로 엶 |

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

- 자동 테스트를 실행하려면 아래 명령을 사용함

```powershell
cargo test --workspace
```

### 데스크톱 앱 실행

- 위 빌드 완료 뒤 아래 명령으로 실행함

```powershell
& "E:\build-cache\appkeep\debug\appkeep-desktop.exe"
```

- 첫 실행 시 화면이 비어 있으면 상단 `새로 확인` 버튼을 눌러 설치 목록과 GitHub 릴리스를 조회함
- 1단계는 조회 전용이므로 동작하지 않는 업데이트 버튼을 두지 않고 `릴리스 페이지 열기`만 제공함
- 화면 단축키는 `↑`/`↓`(목록 이동), `/`(검색창 이동), `Enter`(릴리스 페이지 열기 또는 좁은 창 상세 이동), `Esc`(검색 초기화 또는 상세 닫기)임

## 5. CLI 사용법 (AI 에이전트용)

- 모든 명령의 표준 출력(stdout)에는 결과만, 진행·경고·오류는 표준 오류(stderr)에 출력함
- 모든 명령이 `--json` 옵션을 지원하며 출력 최상위에 `schema_version: "1.0"`을 포함함
- 같은 프로그램은 실행할 때마다 동일한 안정적 `id`를 유지함
- 외부 릴리스 노트는 JSON의 `release.release_notes` 객체에 `untrusted: true`와 경고 문구를 함께 담아 반환함
- 상태를 바꾸는 명령(`link`, `unlink`, `ignore`, `skip`, `dirs add/remove`)은 모두 `--dry-run`을 지원함
- 대화형 입력을 기다리지 않으며 아래 종료 코드로 결과를 구분함

### 종료 코드

| 코드 | 의미 |
|---|---|
| `0` | 정상 완료 (업데이트 없음 또는 조회/변경 성공) |
| `1` | 일반 오류 (입출력, 네트워크, 설정 오류) |
| `2` | 사용법 오류 (잘못된 인자/옵션) |
| `3` | 지정한 프로그램 ID 미존재 |
| `10` | 업데이트 있음 (`check` 또는 `list --outdated`에서 `outdated > 0`) |
| `20` | 일부 확인 실패 (`check`에서 GitHub 일부 실패 또는 `winget_error` 발생, `10`보다 우선) |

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

# 출처·검색어·개수 제한 필터링
appkeep list --source both --query overlay --limit 10 --json

# 상세 정보(버전, 출처 근거, 소유자 변경, 릴리스 노트 원문) 조회
appkeep show sample-app-1a2b3c4d --json

# 미연결 프로그램의 GitHub 저장소 후보 검색 (자동 연결 없음)
appkeep suggest sample-app-1a2b3c4d --json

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
```

### 데이터 저장 위치

| 구분 | 기본 경로 | 테스트/격리 재정의 |
|---|---|---|
| 설정 (`config.json`) | `%APPDATA%\AppKeep` | `APPKEEP_DATA_DIR` |
| 인벤토리 (`inventory.json`) · 캐시 (`cache.json`) · 아이콘 캐시 | `%LOCALAPPDATA%\AppKeep` | `APPKEEP_DATA_DIR` |

- GitHub 토큰은 실행할 때 `gh auth token`으로 받아 메모리에서만 사용하며 위 파일과 로그에 남기지 않음
- `gh` CLI가 없거나 로그인되지 않은 상태에서도 비인증 모드로 동작함

## 6. 라이선스

- 본 프로젝트는 MIT 라이선스(`LICENSE`)를 따름
- 포함된 Pretendard 글꼴의 라이선스는 `LICENSES/Pretendard-OFL.txt`에 수록되어 있음
