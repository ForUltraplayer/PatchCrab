<p align="center">
  <img src="src-tauri/icons/icon.png" alt="AppKeep" width="96" height="96">
</p>

<h1 align="center">AppKeep</h1>

<p align="center">
  <strong>GitHub · 무설치 · winget · npm · uv 프로그램의 설치 내역과 새 버전을 한 목록에서 확인하는 Windows · Linux 업데이트 도구</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4" alt="Windows 10/11 x64">
  <img src="https://img.shields.io/badge/ARM64-Windows%2011%20%EC%8B%9C%ED%97%98%ED%8C%90-lightgrey" alt="Windows 11 ARM64 시험판">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%2024.04%20%EC%8B%9C%ED%97%98%ED%8C%90-lightgrey" alt="Linux(Ubuntu 24.04) 시험판">
  <img src="https://img.shields.io/badge/Built%20with-Tauri%20v2%20%C2%B7%20Rust-orange" alt="Tauri v2 · Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue" alt="MIT License"></a>
</p>

<p align="center">
  한국어 · <a href="README.en.md">English</a><br>
  <a href="#특징">특징</a> ·
  <a href="#설치">설치</a> ·
  <a href="#빠른-시작">빠른 시작</a> ·
  <a href="#세부-레퍼런스">세부 레퍼런스</a> ·
  <a href="#소스에서-빌드">빌드</a> ·
  <a href="#라이선스">라이선스</a>
</p>

---

AppKeep은 GitHub 릴리스로 직접 받은 프로그램, 무설치 프로그램, winget 패키지, npm · uv 전역 도구의 설치 내역과 새 버전을 한 목록에서 보여 주는 Windows 데스크톱 앱과 CLI(`appkeep`)입니다. Linux(우분투 중심, 시험판)에서는 winget 대신 apt, flatpak, snap 패키지를 함께 보여 줍니다.

받을 수 있는 업데이트로 해결되는 확인된 취약점이 있을 때만 `보안 수정`을 부가 기능으로 표시합니다. 보안 프로그램이나 백신이 아니며, 취약점 전수 점검을 목적으로 하지 않습니다.

![AppKeep Preview](docs/preview.png)

> [!NOTE]
> **선택 업데이트 전용**: 사용자가 직접 고르고 확인한 항목만 업데이트합니다. 자동 업데이트, 예약 실행, 상시 실행(백그라운드 감시) 기능은 제공하지 않습니다.

## 특징

- **여러 출처 통합 조회**: HKLM 64/32비트 · HKCU 제거 목록, winget 패키지, `%LOCALAPPDATA%\Programs`와 사용자 지정 무설치 폴더, npm 전역 폴더, uv 도구 폴더를 한 목록에서 확인합니다. 같은 프로그램이 winget과 GitHub 양쪽에 있으면 한 행으로 합칩니다.
- **근거 기반 출처 연결 & 저장소 변경 추적**: 설치 정보 URL, 제작자 URL, NTFS `Zone.Identifier`, 다운로드 폴더의 압축 파일 출처가 정확히 일치할 때만 연결하며, 이름만 비슷한 저장소는 사용자 확인용 후보로만 제시합니다. GitHub 301/302 리다이렉트로 소유자 변경과 이름 변경도 표시합니다.
- **winget ID 직접 확정**: winget에 있는데도 이름이 달라 연결되지 않은 프로그램은 같은 이름의 후보를 찾아 설치된 프로그램과 대조하고, 사용자가 확정한 ID로만 새 버전을 확인합니다.
- **버전을 알 수 없는 파일 판정**: 버전 정보가 없는 무설치 파일은 연결된 저장소의 릴리스 파일과 해시(SHA-256)가 같을 때 그 버전으로 판정하고 근거를 표시합니다.
- **설치 정보가 낡은 프로그램 판정**: 스스로 업데이트하는 프로그램은 설치 정보에 이전 버전이 남을 수 있습니다. 실행 파일의 버전이 최신 버전 이상이고 같은 제품의 버전으로 확인되면 `최신`으로, 확실하지 않으면 `확인 필요`로 표시합니다.
- **선택 업데이트 · 검증 · 무설치 백업/되돌리기**: `winget`은 계획된 `--version`으로 고정 실행하고, GitHub 설치 파일은 `Zone.Identifier`를 유지한 채 표시 실행하며, 무설치 프로그램은 SHA-256 검증, Authenticode 서명자 비교, 설정 파일 보존(`new-defaults`), 백업 및 실패 시 변경분 복원을 지원합니다.
- **프로그램이 사라질 수 있는 업데이트 확인**: 기존 버전을 먼저 지우고 새 버전을 설치하는 winget 업데이트를 미리 알리고, 따로 확인한 때만 실행합니다. 실패하면 프로그램이 아직 있는지 다시 확인하고, 없어졌으면 다시 설치하는 방법을 안내합니다. 실패 이유는 공식 문서의 뜻에 맞춰 설명합니다.
- **실행 중인 프로그램 닫기 & 실행 중 멈추기**: 실행 중인 프로그램은 단추를 눌렀을 때만 닫기를 요청하고, 저장 여부를 물으면 대답할 때까지 기다립니다. 강제 종료는 한 번 더 확인합니다. 여러 개를 업데이트하는 중에는 `이것만 끝내고 멈추기`로 멈추고 나중에 남은 것만 이어서 할 수 있습니다.
- **설치 범위 유지**: 프로그램이 모든 사용자용인지 현재 사용자용인지 표시하고, 업데이트가 범위를 바꾸거나 다른 범위에 하나 더 설치하지 않게 막습니다. 관리자 권한이 필요하거나 관리자 권한에서 설치할 수 없는 업데이트는 실행하기 전에 이유를 알려 줍니다. 관리자 권한이 필요한 항목은 그것만 모아 확인한 뒤 관리자 권한으로 이어서 할 수 있습니다.
- **서비스와 드라이버 확인**: 업데이트하려면 멈춰야 하는 서비스를 미리 보여 주고, 확인한 때만 멈췄다가 업데이트가 실패해도 다시 켭니다. 드라이버를 바꾸는 업데이트는 따로 확인받고, 끝난 뒤 다시 시작해야 하는지 알려 줍니다.
- **느린 회선에서도 끝까지 받는 다운로드**: 데이터가 들어오는 동안에는 시간 제한으로 끊지 않고, 끊기면 이어받습니다. 실행하기 전에 받을 크기와 모자란 디스크 공간을 표시하고, 실패한 항목만 다시 실행할 수 있습니다.
- **로컬 로그 & 진단 파일**: 업데이트와 삭제의 단계별 로그를 PC에만 보관하고(최대 5 MB), 제보할 때 붙일 진단 파일을 만듭니다. 사용자 이름, PC 이름, 비밀 값은 가리고 자동으로 보내지 않습니다. 업데이트 도중에 앱이 꺼졌으면 다음에 열 때 결과를 확인해 알립니다.
- **업데이트 영향 필터 & `출처 모름` 정리**: 프로그램마다 `영향 작음`, `영향 보통`, `영향 큼`, `영향 모름`을 표시하고, 영향별로 걸러 보거나 `모두 선택`할 수 있습니다. 기존 버전을 먼저 지우는 업데이트는 `영향 큼`으로 판정합니다. `영향 큼`은 `모두 선택`에서 빠지며, `큼`만 걸러 볼 때는 함께 선택할 수 있습니다. `출처 모름` 묶음(서명 없음 우선 정렬), 한 줄 메모(200자 이하, 검색 포함), 드래그 앤 드롭 `직접 등록`도 제공합니다.
- **받은 파일 분리**: 다운로드 폴더에 남은 설치 파일과 이전 실행 파일은 `받은 파일`로 따로 접어 두어 설치된 프로그램으로 오해하지 않게 합니다. 파일을 옮기거나 지우지 않습니다.
- **npm · uv 도구 업데이트**: 전역 도구의 설치된 버전, 최신 버전, 배포 날짜를 같은 목록에 표시하고, 다른 프로그램과 함께 선택해 업데이트합니다. 화면에 표시한 버전을 정확히 지정해 설치하며, 이전 버전을 다시 설치해 되돌릴 수 있습니다. npm 공개 저장소와 PyPI에서 설치한 도구만 실행합니다.
- **Linux의 apt · flatpak · snap (시험판)**: 직접 설치한 패키지만 목록에 표시하고 배포판 기본 패키지는 뺍니다. 고르지 않은 패키지가 함께 바뀌거나 지워지면 먼저 보여 주고 따로 확인받습니다. 관리자 권한은 필요한 명령 하나에만 요청합니다. GitHub에서 받은 AppImage, 압축 파일, 단일 실행 파일, `.deb`도 업데이트합니다.
- **프로그램 삭제**: 등록된 제거 프로그램, Windows Installer, winget으로 삭제하거나 무설치 프로그램을 휴지통으로 옮깁니다. 한 번에 하나씩 내용을 확인한 뒤 실행하고, 실제로 없어졌는지 다시 확인합니다.
- **부가 기능: 확인된 `보안 수정` 표시**: 받을 수 있는 업데이트로 해결되는 확인된 취약점이 있을 때만 목록에 `보안 수정`을 표시하고 `업데이트 있음` 안에서 위에 둡니다. 상세 화면에서 이유와 접어 둔 `근거`(식별 번호, 심각도, 버전 범위, 수정 버전, 자료, 확인 시각, 원문 링크)를 확인할 수 있습니다.
- **오프라인 UI & 에이전트용 CLI**: 로컬 번들(Pretendard 서브셋 woff2, `lucide-react`)만으로 동작하며 외부 웹폰트나 CDN을 요청하지 않습니다. 핵심 판정 로직을 공유하는 `appkeep` CLI가 `--json`(`schema_version: "2.0"`), `--dry-run`, 종료 코드를 지원합니다.
- **한국어 · 영어 · 일본어 지원**: 화면과 CLI가 한국어, 영어, 일본어로 표시됩니다. 처음에는 Windows 표시 언어를 따르며(지원하지 않는 언어는 영어), `설정`의 `언어`나 CLI `--lang`으로 바꿀 수 있습니다. 저장소 소개, 릴리스 노트, 보안 공지 제목, winget 출력은 원문으로 표시합니다.

## 설치

아직 공개 배포 파일이 없으므로 [소스에서 빌드](#소스에서-빌드)하여 실행 파일(`appkeep-desktop.exe`, `appkeep.exe`)을 직접 만들어 사용합니다.

| 항목 | 내용 |
|---|---|
| 운영체제 | Windows 10/11 (x64)<br>Windows 11 (ARM64, 시험판)<br>Linux (x64 · ARM64, Ubuntu 24.04 이상, 시험판) |
| 필수 런타임 | Windows: WebView2 런타임<br>Linux: WebKitGTK 4.1(`deb`는 함께 설치, AppImage는 파일에 포함) |
| 설정 경로 | Windows: `%APPDATA%\AppKeep\config.json`<br>Linux: `~/.config/appkeep/config.json` |
| 데이터 경로 | Windows: `%LOCALAPPDATA%\AppKeep`<br>Linux: `~/.local/share/appkeep` · `~/.cache/appkeep`<br>(`APPKEEP_DATA_DIR`로 재정의 가능) |
| 로그 경로 | Windows: `%LOCALAPPDATA%\AppKeep\logs`<br>Linux: `~/.local/share/appkeep/logs`<br>(앱을 끈 뒤 폴더를 지워도 됨) |

> [!NOTE]
> **Windows ARM64는 시험판입니다.** GitHub Actions의 Windows 11 ARM64 가상 머신에서 빌드, 자동 테스트, CLI 실행, 창 표시까지 확인했습니다. 사람이 실제 ARM64 PC에서 사용해 본 적은 없으며, 프로그램 업데이트와 삭제를 끝까지 실행해 보지도 않았습니다. 확인한 범위는 [docs/design.md](docs/design.md#지원-플랫폼)에 있습니다.

> [!NOTE]
> **Linux는 시험판입니다.** Ubuntu 24.04(x64)에서 apt, flatpak, snap, AppImage, 압축 파일의 업데이트와 삭제, npm과 uv 도구의 업데이트를 끝까지 실행해 확인했습니다. ARM64는 GitHub Actions의 Ubuntu 24.04 가상 머신에서 빌드, 자동 테스트, CLI 실행, `deb` 설치와 삭제, 창 표시까지 확인했습니다. 창은 가상 화면에서만 확인했고, 실제 GNOME · KDE 바탕 화면에서 사용해 본 적은 없습니다. dnf와 rpm은 지원하지 않습니다. 확인한 범위는 [docs/design.md](docs/design.md#지원-플랫폼)에 있습니다.

## 빠른 시작

### 화면

| 작업 | 방법 |
|---|---|
| 목록과 새 버전 조회 | 첫 실행 시 상단 `업데이트 확인` 버튼 클릭 |
| 선택 업데이트 | `업데이트 있음` · `최근 출시` 체크(또는 `모두 선택`) → 하단 실행 막대 `선택한 프로그램 업데이트` → 방식 · 파일 · 검증 · 되돌리기 확인 후 실행 |
| 프로그램 하나만 업데이트 | 프로그램 선택 → 상세 오른쪽 위 `이 프로그램 업데이트` → 확인 후 실행(목록에서 체크한 항목은 그대로 유지) |
| 영향별로 보기 | 출처 탭 옆 `영향` 필터에서 `작음` · `보통` · `큼` · `모름` 선택(여러 개 가능) |
| 실행 중인 프로그램 업데이트 | 확인 창에서 `닫고 업데이트에 포함` → 저장 여부를 묻는 창이 뜨면 대답 → 닫힌 뒤 업데이트 실행 |
| 업데이트 멈추기 | 진행 창에서 `이것만 끝내고 멈추기` → 결과 창에서 `남은 n개 이어서 하기` |
| npm · uv 도구 | 상단 `npm · uv` 탭 → 새 버전이 있는 도구 체크 → `선택한 프로그램 업데이트` → 실행할 명령과 설치 위치 확인 후 실행 |
| winget ID 확정 | 연결되지 않은 프로그램 선택 → 상세 `winget ID 찾기` → 후보의 버전과 주의 문구 확인 → `이 ID로 확정` |
| 프로그램 삭제 | 프로그램 선택 → 상세 맨 아래 `삭제...`(우클릭 메뉴에도 있음) → 방법 · 위치 · 되돌리기 여부 확인 후 실행 |
| 진단 파일 만들기 | `설정` 맨 아래 또는 실패한 결과의 `진단 파일 만들기` → 들어가는 파일과 가린 곳 확인 → `저장 위치 선택`(저장한 폴더가 열림) |
| `보안 수정` 근거 | `보안 수정` 표시 항목 선택 → 상세 상단 이유 확인 → `근거` 펼치기 |
| 직접 등록 · 출처 모름 | 상단 `직접 등록` 또는 파일/폴더 드래그 앤 드롭(이동 · 실행 · 삭제 없음) · `출처 모름` 탭에서 서명 상태별 확인 |
| 표시 언어 변경 | `설정` → `언어`에서 `한국어` · `English` · `日本語` 선택 후 `저장`(CLI에도 반영 · 한 번만 바꿀 때는 `--lang`) |

| 단축키 | 동작 |
|---|---|
| `↑` / `↓` | 목록 이동 |
| `/` | 검색창 이동 |
| `Enter` | 릴리스 페이지 열기(좁은 창에서는 상세 이동) |
| `Esc` | 검색 초기화 또는 상세 닫기 |

### CLI

```powershell
# 설치된 프로그램 전체 검색 (네트워크 미호출)
appkeep scan --json

# GitHub 릴리스 · winget · 보안 자료 확인
appkeep check --json

# 표시 언어 한 번만 변경
appkeep --lang en list --outdated

# 업데이트 있음 / 보안 정보 항목 필터링
appkeep list --outdated --json
appkeep list --security --json

# 상세 조회
appkeep show sample-app-1a2b3c4d --json

# 업데이트 계획 생성 후 plan_id 대조 실행 (전체 일괄 옵션 없음)
appkeep update sample-app-1a2b3c4d --json
appkeep update sample-app-1a2b3c4d --plan plan-0123456789ab --yes --progress-json --json

# 삭제 계획 확인 (실행하려면 출력된 계획 ID와 --yes 필요)
appkeep uninstall sample-app-1a2b3c4d --json

# 진단 파일에 들어갈 내용 확인 후 저장
appkeep diagnose
appkeep diagnose --out appkeep-diagnostics.zip
```

Linux에서도 명령은 같습니다. apt가 아는 새 버전은 이 PC의 패키지 목록이 기준이므로, 오래되었으면 먼저 새로 받습니다.

```bash
# apt 패키지 목록 새로 받기 (sudo 비밀번호 필요)
appkeep refresh-index
appkeep check
appkeep list --source apt --outdated
```

전체 명령, 옵션, `--lang` 규칙, JSON `_i18n` 코드 필드, 종료 코드, `schema_version` 이력, 데이터 저장 위치는 [docs/cli.md](docs/cli.md)에서 확인할 수 있습니다.

## 세부 레퍼런스

<details>
<summary><strong>외부로 보내는 값과 개인정보 보호</strong></summary>

| 대상 | 보내는 값 | 전송 시점 |
|---|---|---|
| npm 저장소 (`registry.npmjs.org`) · PyPI (`pypi.org`) | 해당 저장소에서 설치한 도구의 이름과 설치된 버전(도구별 개별 요청) | `check` · `업데이트 확인` |
| GitHub 보안 공지 (`api.github.com`) | 연결된 저장소 이름(`owner/repo`) | `check` · `업데이트 확인` |
| CISA KEV (`www.cisa.gov`) | 없음(전체 목록 다운로드 후 로컬 대조) | `check` · `업데이트 확인` |
| NVD (`services.nvd.nist.gov`) | CVE 번호만(1회 확인 최대 5건) | `check` · `업데이트 확인` |
| winget 패키지 저장소 (`raw.githubusercontent.com`) | 새 버전이 있는 winget 패키지의 ID와 새 버전 번호 | `check` · `업데이트 확인` |
| GitHub 검색 API (`api.github.com`) | 검색 대상 프로그램 이름 | 사용자 클릭 · `suggest` 실행 |
| Linux: flatpak 원격 저장소 · snap 스토어 | `flatpak`과 `snapd`가 새 버전을 물을 때 직접 보내는 값 | `check` · `업데이트 확인` |
| Linux: apt 저장소 | `apt-get update`가 직접 보내는 값 | `refresh-index` · `패키지 목록 새로 받기` 클릭 |

- **브라우저 다운로드 기록과 방문 기록은 읽지 않습니다.**
- 설치 목록 전체를 한 번에 보내지 않으며, 컴퓨터 이름, 사용자 이름, 설치 경로도 보내지 않습니다.
- 다른 저장소, git, 로컬 폴더, 파일 주소로 설치했다고 확인된 도구 이름은 npm 저장소나 PyPI에 보내지 않습니다.
- GitHub 토큰은 `gh auth token`으로 받아 메모리에서만 사용하며 파일과 로그에 남기지 않습니다.
- 로그와 진단 파일은 PC에만 만들며 자동으로 보내지 않습니다. 들어가는 것, 가리는 것, 지우는 방법은 [docs/security-data.md](docs/security-data.md#로컬-로그와-진단-파일)에 있습니다.
- 릴리스 노트와 외부 소개는 HTML, 스크립트, 링크를 실행하지 않고 평문으로만 표시하며, 링크는 `https://` 주소만 기본 브라우저로 엽니다.
- 전체 자료 목록과 보관 기간 · 요청 상한은 [docs/security-data.md](docs/security-data.md)에서 확인할 수 있습니다.

</details>

<details>
<summary><strong>보안 표시와 검증의 한계</strong></summary>

- **보안 정보가 없다는 표시는 취약점이 없다는 뜻이 아닙니다.** 조회 대상이 아님, 조회했으나 자료가 없음, 조회 실패, 조회 대기를 나누어 표시합니다.
- **체크섬(SHA-256) 검증은 파일 손상이나 전송 중 변조를 잡을 뿐, 제작자 계정이 탈취되거나 악성 릴리스 자체가 올라온 경우를 막지 못합니다.**
- **npm · uv 도구의 설치 스크립트**: 업데이트하는 동안 패키지의 설치 스크립트가 실행될 수 있습니다. 다른 저장소, git, 로컬 폴더에서 설치한 도구는 업데이트하지 않습니다.
- **먼저 지우는 업데이트의 한계**: 패키지 정보를 읽지 못하면 `확인하지 못함`으로 표시하므로, 그때는 필요한 파일을 먼저 백업하세요. 프로그램이 삭제되면 다시 설치하는 방법만 안내하며 자동으로 복구하지 않습니다.
- **이어받기의 한계**: 앱을 껐다 켜면 처음부터 다시 받습니다. winget, npm, uv가 스스로 받는 파일의 크기와 진행률은 표시하지 못합니다.
- **진단 파일의 한계**: 알려진 형식의 비밀 값만 가리므로, 다른 사람에게 보내기 전에 ZIP을 열어 확인하세요.
- **닫지 않는 프로그램**: 게임, 안티치트가 있는 프로그램, Windows 구성 요소, 드라이버, Python 같은 실행 환경은 닫지 않습니다. 직접 닫은 뒤 업데이트하세요. 서비스는 그 프로그램의 것이 확실하고 관리자 권한이 있을 때만 멈춥니다.
- **삭제의 한계**: 설정과 저장 파일은 남을 수 있으며 남은 폴더를 찾아 지우지 않습니다. 휴지통으로 옮긴 무설치 프로그램만 되돌릴 수 있습니다. 드라이버, 런타임, Windows 구성 요소는 삭제할 수 없게 막습니다.
- **winget ID 확정의 한계**: winget은 이름으로 대조하므로 시험판(Beta, Nightly) 패키지도 일치로 나올 수 있습니다. 잘못 확정하면 업데이트할 때 다른 종류로 바뀔 수 있어 후보에 주의 문구를 표시합니다.
- **Linux의 한계**: 배포판 패키지의 보안 정보는 확인하지 않습니다. apt 패키지와 `.deb`로 설치한 프로그램은 되돌릴 수 없습니다. 앱에서 관리자 권한을 얻으려면 비밀번호 확인 창을 띄우는 프로그램(PolicyKit 인증 프로그램)이 바탕 화면에 있어야 합니다.
- 보안 정보와 업데이트 영향(`영향 작음`, `영향 보통`, `영향 큼`, `영향 모름`)은 서로 영향을 주지 않습니다. `영향 큼` 프로그램은 보안 수정이어도 `모두 선택`에 포함하지 않습니다(영향 필터에서 `큼`만 선택한 경우 제외).
- 제작자가 릴리스 노트에 보안 수정이라고 적은 것만으로는 `보안 수정`을 표시하거나 3일 대기(`최근 출시`)를 줄이지 않습니다.
- 세부 한계(하위 패키지 미확인, winget 적용 제품 9종, GitHub 최근 100건 조회, npm GHSA/출처 판별 한계)는 [docs/security-data.md](docs/security-data.md)에서 확인할 수 있습니다.

</details>

<details>
<summary><strong>상세 문서</strong></summary>

| 문서 | 내용 |
|---|---|
| [docs/cli.md](docs/cli.md) | CLI 공통 규약 · 종료 코드 · 전체 명령과 예시 · `schema_version` 이력 · 데이터 저장 위치 |
| [docs/security-data.md](docs/security-data.md) | 보안 자료 · 외부 전송 값 · 로그와 진단 파일 · 표시의 뜻 · 한계 |
| [docs/design.md](docs/design.md) | 기술 구성과 대안 검토 · 디자인 참고 출처 · 기능별 상세 동작 |
| [docs/glossary.md](docs/glossary.md) | 한국어 · 영어 · 일본어 용어표 · 작성 규칙 · 언어 파일 구성 |

</details>

## 소스에서 빌드

Rust 1.97+ (edition 2024), Node.js 20+(`npm test`와 `npm run check:screens`는 22.18+), Windows WebView2 런타임이 필요합니다.

ARM64 PC에서는 같은 명령으로 ARM64용 실행 파일을 만듭니다. Visual Studio의 ARM64용 MSVC 빌드 도구와 `clang`(LLVM)이 추가로 필요하며, `clang`은 PATH에 있어야 합니다.

```powershell
# (선택) 병렬 빌드 수와 출력 폴더 분리
$env:CARGO_BUILD_JOBS = "12"
$env:CARGO_TARGET_DIR = "<출력 폴더>"

# 의존성 설치 · 프런트엔드 빌드 · 워크스페이스 빌드
npm install --no-audit --no-fund
npm run build
cargo build --workspace

# 자동 테스트
cargo test --workspace
npm test

# 화면 배치 점검 (npm run build 뒤, 창 없는 Edge 사용)
npm run check:screens

# 릴리스 빌드
cargo build --release -p appkeep-cli
cargo build --release -p appkeep-desktop --features tauri/custom-protocol
```

`CARGO_TARGET_DIR`를 지정하지 않았다면 릴리스 빌드 결과물은 `.\target\release\`에 생성되며 아래 명령으로 데스크톱 앱을 실행합니다.

```powershell
.\target\release\appkeep-desktop.exe
```

### Linux

Ubuntu 24.04에서 아래 패키지를 먼저 설치합니다. AppImage와 `deb`는 빌드한 배포판보다 오래된 배포판에서 실행되지 않을 수 있습니다.

```bash
# 빌드에 필요한 패키지
sudo apt install build-essential curl file libssl-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf xdg-utils

# 의존성 설치 · 자동 테스트
npm install --no-audit --no-fund
npm run build
cargo test --workspace
npm test

# CLI
cargo build --release -p appkeep-cli

# 데스크톱 앱 (deb · AppImage)
npx tauri build --bundles deb,appimage
```

결과물은 `target/release/appkeep`, `target/release/bundle/deb`, `target/release/bundle/appimage`에 생성됩니다. `npm run check:screens`는 `BROWSER_PATH`에 Chromium 계열 브라우저의 실행 파일을 지정해야 합니다.

```bash
# deb 설치 · 삭제
sudo apt install ./target/release/bundle/deb/AppKeep_*.deb
sudo apt remove app-keep

# AppImage 실행
chmod +x target/release/bundle/appimage/AppKeep_*.AppImage
./target/release/bundle/appimage/AppKeep_*.AppImage
```

## 번역 참여

영어와 일본어 번역은 원어민 검토를 받지 않았습니다. 문구는 `locales/<언어>`(`ko`, `en`, `ja`)에 있으며 용어 기준은 [docs/glossary.md](docs/glossary.md)를 따릅니다. 문구를 수정한 뒤 아래 명령으로 누락된 키와 자리표시 불일치를 확인합니다.

```powershell
cargo test -p appkeep-i18n
```

## 라이선스

본 프로젝트는 [MIT 라이선스](LICENSE)를 따릅니다. 포함된 Pretendard 글꼴은 SIL OFL 1.1 라이선스([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt))를 따릅니다.
