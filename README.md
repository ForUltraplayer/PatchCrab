<p align="center">
  <img src="src-tauri/icons/icon.png" alt="PatchCrab" width="96" height="96">
</p>

<h1 align="center">PatchCrab</h1>

<p align="center">
  <strong>어디서 받았는지 잊은 프로그램까지 한 목록에서 챙기는 Windows · Linux 업데이트 도구</strong>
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
  <a href="#설치">설치</a> ·
  <a href="#처음-할-일">처음 할 일</a> ·
  <a href="#하지-않는-일">하지 않는 일</a> ·
  <a href="#자주-묻는-질문">자주 묻는 질문</a> ·
  <a href="#비슷한-도구">비슷한 도구</a> ·
  <a href="#자세한-문서">자세한 문서</a>
</p>

---

GitHub에서 직접 받은 프로그램, 압축만 풀어 쓰는 무설치 프로그램, npm이나 uv로 설치한 도구는 새 버전이 나와도 알려 주는 곳이 따로 없습니다. PatchCrab(패치크랩)은 이런 프로그램을 winget에 등록된 프로그램과 함께 한 목록에 모아 새 버전을 확인하고, 고른 것만 업데이트합니다.

- **출처를 찾아 줍니다.** 설치 정보와 파일에 남은 다운로드 출처 표시를 대조해 어느 GitHub 저장소나 winget 패키지에서 온 프로그램인지 연결합니다. 이름만 비슷하면 연결하지 않고 후보로만 보여 줍니다.
- **실행하기 전에 위험을 알립니다.** 기존 버전을 먼저 지우는 업데이트, 관리자 권한이 필요한 업데이트, 실행 중인 프로그램, 멈춰야 하는 서비스, 검증할 수 없는 파일을 미리 보여 줍니다.
- **되돌릴 수 있습니다.** 무설치 프로그램은 백업으로, npm과 uv 도구는 이전 버전을 다시 설치해 되돌립니다. 설치 파일과 winget으로 업데이트한 프로그램은 되돌릴 수 없으므로 실행하기 전에 그렇게 표시합니다.
- **화면과 명령이 같습니다.** 같은 일을 하는 CLI(`pcrab`, 짧게 치려고 제품 이름과 다르게 정했습니다)가 있고, AI 에이전트가 쓸 수 있도록 JSON 출력과 계획 확인 절차를 갖췄습니다.

한국어, 영어, 일본어로 쓸 수 있습니다. Linux(우분투 중심, 시험판)에서는 winget 대신 apt, flatpak, snap 패키지를 함께 보여 줍니다.

![업데이트할 프로그램의 목록과 상세 화면](docs/preview.png)

## 설치

[릴리스 페이지](https://github.com/ForUltraplayer/PatchCrab/releases/latest)에서 PC에 맞는 파일 하나를 받습니다. 앱과 CLI가 함께 들어 있습니다(AppImage에는 앱만 있습니다).

| 환경 | 파일 | 비고 |
|---|---|---|
| Windows 10 · 11 (x64) | `PatchCrab_<버전>_windows_x64-setup.exe` | 대부분의 PC. 현재 사용자용으로 설치하며 관리자 권한이 필요 없음 |
| Windows 10 · 11 (x64), 설치하지 않고 사용 | `PatchCrab_<버전>_windows_x64_portable.zip` | 압축을 풀고 `patchcrab-desktop.exe` 실행 |
| Windows 11 (ARM64, 시험판) | `PatchCrab_<버전>_windows_arm64-setup.exe` · `_portable.zip` | ARM64 PC에서는 x64용 대신 이 파일을 사용 |
| Ubuntu 24.04 이상 (x64 · ARM64, 시험판) | `PatchCrab_<버전>_linux_<x64 또는 arm64>.deb` | `sudo apt install ./<파일>` |
| Ubuntu 24.04 이상, 설치하지 않고 사용 | `PatchCrab_<버전>_linux_<x64 또는 arm64>.AppImage` | 실행 권한을 준 뒤 실행 |

- **WebView2**: Windows에서 화면을 표시할 때 Microsoft Edge WebView2 런타임을 씁니다. Windows 11과 대부분의 Windows 10에는 이미 있습니다. 없으면 설치 파일이 Microsoft에서 받아 설치하므로 그때만 인터넷이 필요합니다. 무설치 ZIP은 설치하지 않고 받을 곳을 안내합니다.
- **명령어**: 파일을 설치한 다음 화면에서 `pcrab` 명령을 PATH에 추가할지 고릅니다. 고르지 않으면 PATH를 바꾸지 않습니다. `deb`는 `/usr/bin/pcrab`에 설치합니다.
- **새 버전**: PatchCrab도 목록에 나오지만 스스로 바꾸지는 않습니다. 릴리스 페이지에서 새 설치 파일을 받아 그대로 실행하면 설정과 기록을 유지한 채 바뀝니다.
- **제거**: Windows의 `설정` → `앱`에서 제거합니다. 설정, 기록, 백업은 남겨 두며, 제거 화면에서 고르고 한 번 더 확인하면 함께 지웁니다.

설치 파일은 약 11MB입니다. 프로그램 234개가 든 목록으로 개발 PC(Windows 11 x64, Ryzen 7 9800X3D)에서 5번씩 잰 중앙값은 다음과 같습니다. 앱을 켜서 목록이 준비되기까지 0.6초, 켜 둔 동안의 메모리는 WebView2까지 합쳐 전용 약 116MB(공유 메모리를 프로세스마다 더하면 약 430MB)입니다. GitHub에 로그인한 상태에서 처음 확인할 때 21초, 연결된 저장소 35개까지 모두 다시 확인할 때 9초가 걸렸습니다. PC와 인터넷 속도에 따라 달라집니다.

ARM64와 Linux는 시험판입니다. 무엇을 확인했고 무엇을 확인하지 못했는지는 [사용 안내](docs/guide.md#시험판의-확인-범위)에 있습니다.

### Windows에서 경고가 나올 때

PatchCrab에는 아직 코드 서명 인증서가 없습니다. 그래서 `알 수 없는 게시자`로 표시되고, 받은 사람이 적은 새 파일이라 Microsoft Defender SmartScreen이 경고할 수 있습니다. 경고를 끄지 말고, 실행하기 전에 받은 파일이 릴리스에 올린 파일과 같은지 확인하세요.

1. 파일은 위의 릴리스 페이지에서만 받습니다.
2. PowerShell에서 받은 파일의 SHA-256을 계산합니다.

   ```powershell
   Get-FileHash .\PatchCrab_0.1.0_windows_x64-setup.exe
   ```

3. 같은 릴리스의 `SHA256SUMS.txt`에 적힌 값과 비교합니다. 다르면 실행하지 말고 파일을 지우세요.
4. GitHub CLI(`gh`)가 있으면 이 저장소의 GitHub Actions에서 만든 파일인지도 확인할 수 있습니다.

   ```powershell
   gh attestation verify .\PatchCrab_0.1.0_windows_x64-setup.exe --repo ForUltraplayer/PatchCrab
   ```

값이 같다는 것은 릴리스에 올린 파일 그대로라는 뜻이며, 프로그램에 문제가 없다는 보증은 아닙니다.

## 처음 할 일

1. PatchCrab을 열고 `업데이트 확인`을 누릅니다. 처음에는 목록을 만들고 새 버전을 조회하느라 1분쯤 걸릴 수 있습니다.
2. `업데이트 있음`에서 업데이트할 프로그램을 체크하고 `선택한 프로그램 업데이트`를 누릅니다.
3. 방법, 받을 파일, 검증 방법, 되돌릴 수 있는지를 확인한 뒤 실행합니다. 확인해야 할 것이 있는 프로그램은 위쪽에 이유와 함께 나옵니다.
4. 연결되지 않은 프로그램은 상세에서 저장소 후보나 winget ID를 찾아 직접 확정합니다. 자동으로 찾지 못한 무설치 프로그램은 창에 끌어다 놓습니다.

GitHub에서 받은 프로그램이 30개쯤을 넘으면 GitHub CLI로 로그인해 두는 것이 좋습니다. 이유는 [아래](#github-요청-한도에-도달했다고-나옵니다)에 있습니다.

터미널에서는 이렇게 씁니다. 모든 명령과 AI 에이전트가 따를 순서는 [CLI 문서](docs/cli.md)에 있습니다.

```powershell
pcrab check                      # 새 버전 확인
pcrab list --outdated            # 업데이트 있는 프로그램
pcrab update <ID>                # 계획만 표시하고 실행하지 않음
pcrab update <ID> --plan <계획 ID> --yes
```

## 하지 않는 일

- **자동으로 업데이트하지 않습니다.** 예약 실행이나 상시 실행이 없고, 창을 닫으면 모두 끝납니다. 업데이트는 직접 고르고 확인한 것만 실행합니다.
- **설치 목록 전체를 외부로 보내지 않습니다.** 새 버전과 취약점을 조회할 때 해당 저장소나 패키지의 이름처럼 필요한 값만 각 서비스에 따로 보냅니다. 운영자가 받는 서버나 사용 통계는 없습니다.
- **백신이 아닙니다.** 받을 수 있는 업데이트로 해결되는 확인된 취약점이 있을 때만 `보안 수정`을 표시합니다. 표시가 없다고 취약점이 없다는 뜻은 아닙니다.
- **게임을 건드리지 않습니다.** 게임, 안티치트가 있는 프로그램, Windows 구성 요소는 닫거나 끝내지 않습니다. 게임의 새 버전은 게임을 받은 곳에서 확인하세요.
- **새 프로그램을 찾아 설치하지 않습니다.** 이미 설치된 프로그램만 다룹니다.

<details>
<summary><strong>외부로 보내는 값 전체</strong></summary>

| 대상 | 보내는 값 | 전송 시점 |
|---|---|---|
| npm 저장소 (`registry.npmjs.org`) · PyPI (`pypi.org`) | 해당 저장소에서 설치한 도구의 이름과 설치된 버전(도구별 개별 요청) | `check` · `업데이트 확인` |
| GitHub 릴리스 (`api.github.com`) | 연결된 저장소 이름(`owner/repo`)<br>설치 정보에 GitHub 제작자 주소만 있는 프로그램은 제작자 이름과 프로그램 이름으로 만든 저장소 이름 | `check` · `업데이트 확인` |
| winget (`winget` 명령이 직접 접속) | `winget`이 패키지 목록을 받고 조회할 때 직접 보내는 값 | `scan` · `check` · `업데이트 확인` |
| GitHub 릴리스 파일 · winget · npm · PyPI | 업데이트할 파일의 다운로드 요청 | 업데이트를 확인하고 실행했을 때 |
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

## 자주 묻는 질문

**Mac은요?** 돈이 없어서 Mac이 없고, Mac이 없어서 못 만들었습니다. Mac에서 직접 시험해 주실 분이 있으면 이슈로 알려 주세요.

#### GitHub 요청 한도에 도달했다고 나옵니다

GitHub은 로그인하지 않은 PC의 요청을 한 시간에 60번까지만 받습니다. 저장소 하나를 확인할 때 보통 두 번 요청하므로 한 번에 약 30개까지 확인할 수 있습니다. 남은 프로그램은 한도가 초기화된 뒤 다시 확인하면 먼저 확인합니다.

[GitHub CLI](https://cli.github.com)를 설치하고 터미널에서 `gh auth login`으로 로그인하면 한도가 시간당 5,000번으로 늘어납니다. PatchCrab은 `gh`에서 토큰을 받아 메모리에서만 쓰고 저장하지 않습니다.

#### winget이 없어도 쓸 수 있나요?

GitHub, 무설치, npm, uv 프로그램은 그대로 확인합니다. winget에 등록된 프로그램의 새 버전만 확인하지 못합니다. winget은 Microsoft Store의 `앱 설치 관리자`에 들어 있습니다.

#### 목록에 있는데 새 버전을 알려 주지 않는 프로그램이 있습니다

어디서 받았는지 확실하지 않으면 추측해서 연결하지 않습니다. 상세에서 저장소를 직접 연결하거나 winget ID를 찾아 확정하면 다음부터 확인합니다.

#### 업데이트가 실패했습니다

결과 창에 이유와 다음에 할 일이 나옵니다. PatchCrab의 문제로 보이면 `문제 정보 복사`를 눌러 [버그 제보](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=bug.yml)에 붙여 주세요. 진단 파일은 PC에만 만들며 자동으로 보내지 않습니다.

## 비슷한 도구

2026-12-26에 각 도구의 공식 문서와 소스에서 확인한 내용입니다. 실제로 설치해 비교하지는 않았습니다.

| 도구(확인한 버전) | 이럴 때는 그 도구가 낫습니다 | PatchCrab과 다른 점 |
|---|---|---|
| [Komi Store](https://github.com/komi-store/komi-store) 1.9.4 (이전 이름 GitHub Store) | GitHub, Codeberg, Forgejo에서 새 앱을 찾아 설치할 때. Android와 macOS에서 쓸 때 | 설치된 앱을 찾아 저장소와 연결하고 새 버전을 알리는 기능은 Android판에만 있음. 데스크톱판은 받은 설치 파일을 운영체제에 넘기고 설치 기록을 남기지 않음. winget, npm 연동과 CLI는 찾지 못함 |
| [UniGetUI](https://github.com/Devolutions/UniGetUI) 2027.1.0 | winget, Scoop, Chocolatey 같은 여러 패키지 관리자에서 새 프로그램을 찾아 설치할 때. 예약 자동 업데이트나 새 PC로 목록을 옮기는 기능이 필요할 때 | 패키지 관리자에 없는 무설치 프로그램을 GitHub 저장소와 연결하는 기능은 찾지 못함 |
| [winget](https://github.com/microsoft/winget-cli) 1.30.320 | 명령 하나로 winget 패키지를 설치하고 업데이트할 때. PC 구성을 파일로 옮기거나 회사 정책으로 관리할 때 | winget에 등록된 패키지만 업데이트함. PatchCrab도 이 패키지는 winget으로 업데이트함 |
| [Topgrade](https://github.com/topgrade-rs/topgrade) 18.0.0 | 운영체제, 펌웨어, 개발 도구까지 명령 하나로 모두 업데이트할 때. macOS와 BSD에서 쓸 때 | 각 패키지 관리자의 업데이트 명령을 차례로 실행함. 프로그램별 목록이나 출처 연결은 찾지 못함 |

PatchCrab은 이미 설치되어 있는데 출처를 잊었거나 패키지 관리자에 없는 프로그램이 많을 때, 그리고 업데이트마다 내용을 확인하고 싶을 때 맞습니다.

## 자세한 문서

| 문서 | 내용 |
|---|---|
| [사용 안내](docs/guide.md) | 화면에서 하는 일 · 전체 기능 · 저장 위치 · 시험판의 확인 범위 · 한계 |
| [CLI](docs/cli.md) | 명령과 옵션 · 종료 코드 · JSON 형식 · AI 에이전트가 따를 순서 |
| [보안 자료와 외부 전송 값](docs/security-data.md) | 조회하는 자료 · 외부로 보내는 값 · 로그와 진단 파일 |
| [기술 구성과 상세 동작](docs/design.md) | 구성과 대안 검토 · 기능별 판정 방법 |
| [용어집](docs/glossary.md) | 한국어 · 영어 · 일본어 용어 |
| [바뀐 내용](CHANGELOG.md) · [참여 안내](CONTRIBUTING.md) · [보안 제보](SECURITY.md) | 버전별 변경 · 제보와 번역, 소스에서 빌드 · 취약점을 알리는 방법 |

## 라이선스

본 프로젝트는 [MIT 라이선스](LICENSE)를 따릅니다. 포함된 Pretendard 글꼴은 SIL OFL 1.1 라이선스([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt))를 따릅니다. 함께 배포하는 외부 라이브러리의 고지는 설치 폴더의 `licenses\THIRD-PARTY.txt`에 있습니다.
