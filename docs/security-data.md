# 보안 자료와 외부 전송 값

[README로 돌아가기](../README.md) · [English](security-data.en.md)

## 자료와 외부로 보내는 값

| 대상 | 자료 | 보내는 값 | 판정 방법 |
|---|---|---|---|
| npm 도구 | npm 저장소 보안 공지(`registry.npmjs.org`) · 최신 버전 | 도구 이름 · 설치된 버전(도구별 개별 요청) | 설치된 버전과 취약 범위 비교 |
| uv 도구 | PyPI 버전별 취약점 정보(`pypi.org`) · 최신 버전 | 도구 이름 · 설치된 버전(도구별 개별 요청) | PyPI의 해당 버전 취약점 목록 |
| GitHub 연결 프로그램 | 저장소 정보 · 릴리스 목록(`api.github.com`) | 저장소 이름(`owner/repo`) · 설치 정보에 제작자 주소만 있으면 제작자 이름과 프로그램 이름으로 만든 저장소 이름 | 설치된 버전과 릴리스 버전 비교 |
| winget 프로그램의 목록 | `winget list`가 읽는 패키지 목록 | `winget`이 직접 보내는 값 | winget이 알려 준 새 버전 사용 |
| GitHub 연결 프로그램 | 저장소 보안 공지(`api.github.com`) | 저장소 이름(`owner/repo`) | 버전 범위 정확 해석 시에만 비교 |
| winget 프로그램 | CISA KEV(`www.cisa.gov`) · NVD(`services.nvd.nist.gov`) | CISA: 없음 · NVD: CVE 번호만 | `kev_map.rs` 표 대상 제품만 NVD 버전 범위 비교 |
| 실제 공격 여부 | CISA KEV 목록 | 없음(전체 목록 다운로드 후 로컬 대조) | 위 확인 취약점과 식별 번호 일치 시에만 표시 |
| winget 업데이트 방식 | winget 공식 패키지 저장소(`raw.githubusercontent.com/microsoft/winget-pkgs`) | 새 버전이 있는 winget 패키지의 ID · 새 버전 번호(주소에 포함) | 패키지 정보의 `UpgradeBehavior` · 설치 범위 · 필요한 권한 · winget이 저장해 둔 사본이 있으면 전송 없음 |
| flatpak 앱(Linux) | 설치된 원격 저장소(flathub 등) | `flatpak remote-ls --updates`가 저장소에 보내는 값 | 새 버전 확인만 · 보안 정보 미조회 |
| snap 패키지(Linux) | snap 스토어 | `snapd`가 새 버전을 물을 때 보내는 값 | 새 버전 확인만 · 보안 정보 미조회 |
| apt 패키지(Linux) | 이 PC의 패키지 목록 | `check`: 없음 · `refresh-index`나 `패키지 목록 새로 받기` 실행 시: `apt-get update`가 저장소에 보내는 값 | 새 버전 확인만 · 보안 정보 미조회 |
| 저장소 후보 검색 | GitHub 검색 API(`api.github.com`) | 검색 대상 프로그램 이름 | 사용자 클릭 또는 `suggest` 실행 시에만 전송 · 자동 연결 없음 |

- 설치 목록 전체를 한 번에 보내지 않으며, 컴퓨터 이름 · 사용자 이름 · 설치 경로도 보내지 않음
- 브라우저 다운로드 기록과 방문 기록은 읽지 않음
- winget ID 후보는 사용자가 `winget ID 찾기`를 누르거나 `suggest --winget`을 실행할 때만 찾으며, 프로그램 이름을 `winget search --source winget` 명령에 넘김
- 모든 요청에는 프로그램 이름과 버전(`PatchCrab/<버전>`)을 `User-Agent`로 보냄
- 별도 수집 서버와 사용 통계는 없음

### 조회 시점

- 새 버전과 보안 자료는 `check` 실행 또는 화면의 `업데이트 확인` 클릭 시 조회함
- 저장소 연결이나 비교할 패키지 변경 직후에도 대상 프로그램의 새 버전과 보안 자료를 조회함
- 업데이트 계획을 만들 때는 확인 때 읽지 못한 winget 패키지 정보, 릴리스의 체크섬 파일, 설치된 버전의 GitHub 릴리스를 추가로 조회할 수 있음
- `winget`은 `scan` · `check` 실행, `업데이트 확인` 클릭, winget ID 찾기 · 확정, 업데이트 · 삭제 실행과 결과 확인 때 자체 출처에 접속할 수 있음
- 업데이트를 확인할 때 새 버전이 있는 winget 패키지의 ID를 `winget list --id <ID> --exact` 명령에 넘김
- 보안 자료는 24시간 보관하며, 다시 조회하지 못하면 이전 자료와 확인 시각을 표시함
- NVD는 API 키 없이 30초에 5회까지 허용하므로 1회 확인에서 최대 5건만 조회하고, 남은 번호는 다음 확인에서 이어서 조회함
- GitHub 호출은 릴리스 확인을 먼저 수행하며, 남은 호출이 10회 이하이면 보안 공지를 조회하지 않음

### 내려받기

- 업데이트할 파일은 업데이트나 되돌리기를 실행할 때만 내려받음
- GitHub에서 받은 프로그램을 업데이트하면 고른 릴리스 파일을 `github.com`에서 내려받음
- winget 패키지를 업데이트하면 `winget`이 파일을 내려받음
- winget이 WinINet으로 받는 동안 전체 크기를 표시하려고, PatchCrab이 같은 주소에 크기만 묻는 요청(`HEAD`)을 파일마다 한 번 보냄. 요청에는 PatchCrab의 이름과 버전(`User-Agent`)만 들어 있음
- npm · uv 도구를 업데이트하거나 되돌리면 `npm`과 `uv`가 각자의 저장소에서 패키지를 내려받음
- npm · uv 도구를 업데이트하는 동안 패키지의 설치 스크립트가 실행될 수 있음
- Linux에서 apt · flatpak · snap 패키지를 업데이트하면 각 관리자가 설정된 저장소에서 패키지를 내려받음. PatchCrab은 저장소 설정을 바꾸지 않음

### 보내지 않는 값과 저장하지 않는 값

- 파일 해시로 버전을 판정할 때는 이 PC에서 해시를 비교하며 해시를 보내지 않음
- npm 설정에 다른 저장소가 지정된 도구와 git · 로컬 폴더 · 파일 주소로 설치했다고 확인된 도구의 이름은 npm 저장소나 PyPI에 보내지 않음
- GitHub 토큰은 `gh auth token`으로 받아 메모리에서만 사용하며 파일과 로그에 저장하지 않음
- 로컬 로그와 진단 파일은 자동으로 보내지 않음

## 로컬 로그와 진단 파일

| 구분 | 위치 | 만드는 때 |
|---|---|---|
| 로그 | Windows: `%LOCALAPPDATA%\PatchCrab\logs\*.jsonl`<br>Linux: `~/.local/share/patchcrab/logs/*.jsonl` | 앱과 CLI를 실행하는 동안 |
| winget 로그 사본 | `%LOCALAPPDATA%\PatchCrab\logs\winget\*.log` | winget 명령이 실패했거나, 업데이트한 뒤 새 버전을 확인하지 못했을 때 |
| 진단 파일(ZIP) | 사용자가 고른 위치 | 화면의 `진단 파일 저장` 또는 `pcrab diagnose --out`을 실행했을 때만 |

| 진단 파일의 내용 | 파일 |
|---|---|
| PatchCrab · Windows · WebView2 · winget · npm · uv의 버전, 표시 언어, 권한, 설정 요약<br>Linux: 배포판 이름과 버전 · 커널 · apt · flatpak · snap의 버전 | `system.json` |
| 문제가 난 프로그램의 버전, 설치 형식 · 범위 · 위치, 업데이트 출처 | `apps.json` |
| 그 프로그램의 가장 최근 계획(고른 파일, 다른 후보, 막힌 이유) | `plan.json` |
| 그 프로그램의 기록 | `history.json` |
| 그 프로그램과 그 실행의 로그 | `log.jsonl` · `winget/*.log` |
| 전체 프로그램의 요약(`--all-apps`를 넣은 때만) | `all-apps.json` |

| 가리는 내용 | 표시 |
|---|---|
| Windows와 Linux의 사용자 이름 · PC 이름 · 도메인 이름 | `<user>` · `<computer>` · `<domain>` |
| 사용자 SID · 메일 주소 | `<sid>` · `<email>` |
| 토큰 · 비밀번호 · 키 · 인증 헤더 · 쿠키, 주소의 사용자 정보와 쿼리 | `<redacted>` |
| 사내 주소 · 공유 폴더의 서버와 공유 이름 | `<internal>` · `<server>` · `<share>` |
| Windows · Program Files · ProgramData · 사용자 폴더 밖의 폴더 이름, 회사 계정의 OneDrive 폴더 이름 | `<folder>` |
| 공개된 것을 확인하지 못한 GitHub 저장소 | `<repo>` |
| npm 공개 저장소와 PyPI가 아닌 곳에서 설치한 도구 | `<private>` |

- 메모, 받은 파일의 출처, 다른 프로세스의 명령줄은 로그와 진단 파일에 넣지 않음
- 문제가 난 프로그램이 없으면 `system.json`과 특정 프로그램의 것이 아닌 로그만 넣음
- 정해진 형식이 아닌 비밀 값이나, 프로그램이 오류 문장에 적은 사람 이름은 가리지 못할 수 있으므로 보내기 전에 ZIP을 열어 확인함
- 가린 폴더는 드라이브, 파일 이름, 폴더의 깊이만 남음. 예: `D:\<folder>\<folder>\app.exe`
- Windows, Program Files, ProgramData, 사용자 폴더 안의 폴더 이름과 모든 파일 이름은 남음
- 문장 안에서 빈칸이 든 폴더 이름으로 경로가 끝나면 어디까지가 이름인지 알 수 없어 뒷부분이 남을 수 있음
- Linux에서는 `/home`, `/media`, `/run/media`, `/run/user` 아래의 이름과 홈 폴더 안의 폴더 이름을 가리고, `/usr`나 `/opt` 같은 시스템 폴더의 이름은 남김. `localhost`나 `ubuntu`처럼 배포판이 정한 PC 이름은 가리지 않음
- 이름은 경로와 문장에서 가림. JSON의 필드 이름과 정해진 코드, winget 패키지 ID, 등록 이름, 프로그램 이름, 배포 파일 이름, 버전에서는 가리지 않음. 계정이 `admin`, PC가 `MSI`여도 `running_as_admin`과 `MSI.Afterburner`는 그대로 남음
- 폴더 이름이 `.com`이나 `.old` 같은 확장자로 끝나고 뒤에 빈칸이 이어지면 파일로 보아 남을 수 있음
- `user=js`처럼 `=`에 붙은 두 글자 영문 이름은 남을 수 있음
- 두 글자 이하의 이름은 경로 구분자, 따옴표, 빈칸으로 떨어져 있을 때만 가림. `민수의`처럼 조사가 붙거나 `Acme.go`처럼 패키지 ID에 든 것은 남음

### 지우는 방법

1. PatchCrab과 실행 중인 `pcrab` 명령을 끝냄
2. Windows는 `%LOCALAPPDATA%\PatchCrab\logs`, Linux는 `~/.local/share/patchcrab/logs` 폴더를 지움. 다음에 실행하면 새로 만듦
3. 진단 파일은 저장한 위치에서 직접 지움

```powershell
Remove-Item -Recurse "$env:LOCALAPPDATA\PatchCrab\logs"
```

```bash
rm -r ~/.local/share/patchcrab/logs
```

- 업데이트 기록(`history.json`)은 이 폴더에 없으므로 그대로 남음

## 표시의 뜻

| 항목 | 내용 |
|---|---|
| 목록 `보안 수정` 표시 | 받을 수 있는 업데이트로 해결되는 확인된 취약점만 표시 · `업데이트 있음` 내 상단 정렬 |
| 상세 근거 구성 | 이유 · 접어 둔 `근거`(식별 번호 · 심각도 · 버전 범위 · 수정 버전 · 자료 · 확인 시각 · 원문 링크) |
| 업데이트 영향과의 관계 | 보안 정보와 업데이트 영향(`영향 작음` · `영향 보통` · `영향 큼` · `영향 미분류`) 독립 · `영향 미분류`(`tier: one_by_one`, `unclassified: true`)은 선택/업데이트 동작이 `영향 보통`과 동일 · `영향 큼`만 `모두 선택` 미포함(영향 필터에서 `큼`만 선택 시 포함) |
| 3일 대기 단축 조건 | 출시 후 3일간 `최근 출시` 유지 · 실제 공격 사용 또는 심각도 높음 이상 취약점 수정 확인 시 즉시 `업데이트 있음` 이동 |
| 제작자 기재 문구 처리 | 릴리스 노트 주장만으로 `보안 수정` 표시 · 대기 기간 단축 미수행(악성 릴리스 사칭 가능) |
| 외부 원문 표시 | 보안 공지 제목과 취약 버전 범위 원문 미번역 · 외부 원문 그대로 표시<br>릴리스 노트 · 외부 소개: HTML · 스크립트 · 링크 미실행 평문 표시, `https://` 링크만 기본 브라우저에서 열기 |
| 상세 전용 표시 항목 | 업데이트로 해결되지 않는 취약점 · 해당 여부 미확인 공지 · 제작자 기재 내용 · 정보 없음 |

## 한계와 주의

| 항목 | 내용 |
|---|---|
| 정보 없음의 뜻 | 취약점 부재 의미 아님 · 조회 대상 아님/자료 없음/조회 실패/조회 대기(미조회 자료 남음) 구분 표시 |
| 하위 패키지 범위 | 도구 자체 취약점만 확인 · 함께 설치된 하위 패키지 미확인 |
| winget 적용 범위 | `kev_map.rs` 표의 9종 제품(7-Zip · WinRAR · Notepad++ · Git · WPS Office · TeamViewer · Chrome · Firefox(ESR 포함) · Thunderbird) 및 KEV 등재 취약점만 확인 |
| 배포판 패키지(Linux) | apt · flatpak · snap 패키지의 취약점 미조회 · `조회 대상 아님`으로 표시 |
| GitHub 보안 공지 범위 | 저장소당 최근 100건 조회 · 배포 파일 이름의 버전으로 비교하는 프로그램은 공지의 버전과 형식이 달라 미비교 · 자유 서술 범위 해석 불가 시 `해당 여부 확인 필요` 표시 |
| npm 실제 공격 판정 | CVE 번호 미포함 · KEV에 동일 GHSA 번호 기재 시에만 확인 |
| npm 출처 판별 | git · 압축 파일 설치 기록 미보관 · 설치된 버전이 저장소에 없으면 다른 출처 표시(이름 · 버전 모두 동일 시 구분 불가) |
| 체크섬(SHA-256) 검증 한계 | 파일 손상 · 전송 중 변조만 탐지 · 제작자 계정 탈취나 악성 릴리스 자체 업로드 미차단 |
