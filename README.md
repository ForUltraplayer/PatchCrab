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

GitHub에서 받은 프로그램, 압축만 풀어 쓰는 무설치 프로그램, npm이나 uv로 설치한 도구는 새 버전을 알려 주는 곳이 따로 없습니다. PatchCrab(패치크랩)은 이런 프로그램을 winget 프로그램과 함께 한 목록에 모아 새 버전을 확인하고, 고른 것만 업데이트합니다.

- **출처를 찾아 줍니다.** 설치 정보와 파일의 다운로드 출처 정보를 대조해 GitHub 저장소나 winget 패키지에 연결합니다. 이름만 비슷하면 후보로만 보여 줍니다.
- **실행하기 전에 위험을 알립니다.** 기존 버전을 먼저 지우거나 관리자 권한이 필요한 업데이트, 실행 중인 프로그램, 멈춰야 하는 서비스, 검증할 수 없는 파일을 미리 보여 줍니다.
- **가능한 업데이트는 되돌릴 수 있습니다.** 무설치 프로그램은 백업으로, npm과 uv 도구는 이전 버전을 다시 설치해 되돌립니다. 설치 파일과 winget으로 한 업데이트는 되돌릴 수 없으며, 실행 전에 미리 표시합니다.
- **GitHub 링크로 설치합니다.** 저장소 주소를 넣으면 이 PC에 맞는 배포 파일, 검증 수단, 위험을 확인한 뒤 설치하고 설치 이유를 기록합니다. `GitHub 둘러보기`에서 프로그램을 찾아보고 같은 확인을 거쳐 설치할 수도 있습니다.
- **원하는 버전을 씁니다.** 최신이 아닌 릴리스를 고르거나 지금 버전에 고정합니다. 고정해도 보안 수정은 알려 줍니다.
- **앱과 CLI가 같은 일을 합니다.** `pcrab`은 JSON 출력과 계획 확인 절차를 갖춰 AI 에이전트도 쓸 수 있습니다.

한국어, 영어, 일본어로 쓸 수 있습니다. Linux(우분투 중심, 시험판)에서는 winget 대신 apt, flatpak, snap 패키지를 보여 줍니다.

![업데이트할 프로그램의 목록과 상세 화면](docs/preview.png)

## 설치

[릴리스 페이지](https://github.com/ForUltraplayer/PatchCrab/releases/latest)에서 PC에 맞는 파일 하나를 받습니다. 앱과 CLI가 함께 들어 있습니다(AppImage에는 앱만 있습니다).

| 환경 | 파일 | 비고 |
|---|---|---|
| Windows 10 · 11 (x64) | `PatchCrab_<버전>_windows_x64-setup.exe` | 대부분의 PC · 현재 사용자용 설치, 관리자 권한 불필요 |
| Windows 10 · 11 (x64, 무설치) | `PatchCrab_<버전>_windows_x64_portable.zip` | 압축 해제 후 `patchcrab-desktop.exe` 실행 |
| Windows 11 (ARM64, 시험판) | `PatchCrab_<버전>_windows_arm64-setup.exe` · `_portable.zip` | 설치 파일 · 무설치 ZIP |
| Ubuntu 24.04 이상 (x64 · ARM64, 시험판) | `PatchCrab_<버전>_linux_<x64 또는 arm64>.deb` | `sudo apt install ./<파일>` |
| Ubuntu 24.04 이상 (무설치, 시험판) | `PatchCrab_<버전>_linux_<x64 또는 arm64>.AppImage` | 실행 권한 부여 후 실행 |

ARM64와 Linux는 시험판입니다. [확인한 범위와 확인하지 못한 범위](docs/guide.md#시험판의-확인-범위)를 참고하세요.

- **CLI · WebView2**: Windows 설치 파일은 `pcrab`을 PATH에 추가할지 묻고(`.deb`는 `/usr/bin/pcrab`에 설치), WebView2가 없을 때만 받아 설치합니다(Windows 11과 대부분의 Windows 10에는 이미 있습니다).
- **새 버전**: 0.2.0부터는 설정의 `PatchCrab 업데이트 확인`이나 `pcrab self-update`로 업데이트합니다. 0.1.0은 릴리스 페이지의 새 파일을 받아 바꿉니다.
- **제거**: 제거해도 삭제를 선택하지 않으면 설정, 기록, 백업은 남습니다.

시간과 메모리는 개발 PC(Windows 11 x64, Ryzen 7 9800X3D, 프로그램 234개)에서 5번 잰 중앙값입니다.

| 항목 | 결과 |
|---|---|
| 설치 파일 크기 | 약 11 MB |
| 앱 시작(목록 준비까지) | 0.6초 |
| 전용 메모리(WebView2 포함) | 약 116 MB (프로세스별 공유 메모리 합산 시 약 430 MB) |
| 처음 확인(GitHub 로그인) | 21초 |
| 전체 다시 확인(GitHub 로그인, 연결 저장소 35개) | 9초 |

### Windows에서 경고가 나올 때

PatchCrab은 아직 코드 서명이 없어 `알 수 없는 게시자`로 표시되고 Microsoft Defender SmartScreen 경고가 뜰 수 있습니다. 경고를 끄지 말고 실행 전에 파일을 확인하세요.

1. 파일은 위 릴리스 페이지에서만 받습니다.
2. PowerShell에서 SHA-256을 계산해 같은 릴리스의 `SHA256SUMS.txt` 값과 비교합니다. 다르면 실행하지 말고 지우세요.

   ```powershell
   Get-FileHash .\PatchCrab_<버전>_windows_x64-setup.exe
   ```

3. (선택) GitHub CLI(`gh`)가 있으면 이 저장소의 GitHub Actions에서 만든 파일인지도 확인할 수 있습니다.

   ```powershell
   gh attestation verify .\PatchCrab_<버전>_windows_x64-setup.exe --repo ForUltraplayer/PatchCrab
   ```

값이 같으면 릴리스에 올라온 파일 그대로라는 뜻일 뿐, 프로그램에 문제가 없다는 보증은 아닙니다.

## 처음 할 일

1. PatchCrab을 열고 `업데이트 확인`을 누릅니다. 처음에는 전체 목록을 만드느라 다음보다 오래 걸립니다.
2. `업데이트 있음`에서 업데이트할 프로그램을 체크하고 `선택한 프로그램 업데이트`를 누릅니다.
3. 업데이트 방식, 배포 파일, 검증 수단, 되돌리기 가능 여부를 확인한 뒤 실행합니다.
4. 연결되지 않은 프로그램은 상세에서 저장소 후보나 winget ID를 찾아 확정합니다. 자동으로 찾지 못한 무설치 프로그램은 창에 끌어다 놓습니다.

GitHub에서 받은 프로그램이 약 30개를 넘으면 먼저 GitHub CLI로 로그인하세요([이유](#github-요청-한도에-도달했다고-나옵니다)).

터미널에서는 이렇게 씁니다.

```powershell
pcrab check                      # 새 버전 확인
pcrab list --outdated            # 업데이트 있는 프로그램
pcrab update <ID>                # 계획만 표시하고 실행하지 않음
pcrab update <ID> --plan <계획 ID> --yes
pcrab install <owner/repo>        # 설치 계획만 표시하고 실행하지 않음
pcrab discover --feed popular    # GitHub 프로그램 찾아보기
```

모든 명령과 AI 에이전트가 따를 순서는 [CLI 문서](docs/cli.md)에 있습니다.

## 하지 않는 일

- **자동으로 업데이트하지 않습니다.** 기본 상태에는 예약 실행이 없고, 창을 닫으면 모두 끝납니다. 설정에서 `백그라운드에서 업데이트 확인`을 켜면 정한 간격(6~168시간)으로 확인해 알리기만 합니다. 상시 실행하는 프로세스는 없습니다.
- **사용 통계나 전체 설치 목록을 보내지 않습니다.** 별도 수집 서버는 없으며, 각 서비스에는 저장소나 패키지 이름처럼 조회에 필요한 값만 보냅니다.
- **백신이 아닙니다.** 받을 수 있는 업데이트로 해결되는 확인된 취약점이 있을 때만 `보안 수정`을 표시합니다. 표시가 없다고 취약점이 없다는 뜻은 아닙니다.
- **게임을 건드리지 않습니다.** 게임, 안티치트가 있는 프로그램, Windows 구성 요소는 닫지 않습니다.

브라우저의 다운로드 기록과 방문 기록은 읽지 않으며, `gh` 토큰은 메모리에서만 씁니다. 어느 서비스에 무엇을 언제 보내는지는 [보안 자료와 외부 전송 값](docs/security-data.md)에 있습니다.

## 자주 묻는 질문

### Mac은요?

돈이 없어서 Mac이 없고, Mac이 없어서 못 만들었습니다. Mac에서 직접 시험해 주실 분이 있으면 이슈로 알려 주세요.

### GitHub 요청 한도에 도달했다고 나옵니다

로그인하지 않으면 GitHub 요청이 한 시간에 60번으로 제한되어 처음에는 약 30개만 조회할 수 있습니다. 저장소 정보는 24시간 동안 다시 묻지 않으므로 그 안에 다시 확인하면 약 60개까지 늘어납니다. 나머지는 한도가 풀린 뒤 다음 확인에서 먼저 처리합니다. [GitHub CLI](https://cli.github.com)를 설치하고 `gh auth login`으로 로그인하면 시간당 5,000번으로 늘어납니다.

### winget이 없어도 쓸 수 있나요?

네. 다만 winget에 등록된 프로그램의 새 버전은 확인하지 못합니다. winget은 Microsoft Store의 `앱 설치 관리자`에 들어 있습니다.

### 목록에 있는데 새 버전을 알려 주지 않는 프로그램이 있습니다

출처가 확실하지 않으면 추측해서 연결하지 않습니다. 상세에서 저장소를 연결하거나 winget ID를 확정하세요.

### 업데이트가 실패했습니다

PatchCrab의 문제로 보이면 `문제 정보 복사`를 눌러 [버그 제보](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=bug.yml)에 붙여 주세요. 필요하면 `진단 파일 저장`으로 만든 ZIP도 첨부할 수 있습니다. ZIP은 PC에만 저장하며 자동으로 보내지 않습니다.

## 비슷한 도구

2026-12-26에 각 도구의 공식 문서와 소스에서 확인한 내용이며 직접 설치해 비교하지는 않았습니다. '없음'은 그 범위에서 찾지 못했다는 뜻입니다.

| 도구(확인한 버전) | 그 도구가 나은 경우 | PatchCrab과 다른 점 |
|---|---|---|
| [Komi Store](https://github.com/komi-store/komi-store) 1.9.4 (이전 이름 GitHub Store) | GitHub, Codeberg, Forgejo의 새 앱 찾아보기와 설치<br>Android, macOS | 설치된 앱 추적은 Android판에만 있음<br>데스크톱판은 설치 파일을 운영체제에 넘기고 기록을 남기지 않음<br>winget · npm 연동, CLI 없음 |
| [UniGetUI](https://github.com/Devolutions/UniGetUI) 2027.1.0 | winget, Scoop, Chocolatey 등에서 새 프로그램 설치<br>예약 자동 업데이트, 새 PC로 목록 이전 | 패키지 관리자 밖 무설치 프로그램의 GitHub 연결 없음 |
| [winget](https://github.com/microsoft/winget-cli) 1.30.320 | 명령 하나로 winget 패키지 설치와 업데이트<br>파일로 PC 구성 이전, 회사 정책 관리 | winget 패키지만 업데이트(PatchCrab도 winget 패키지는 winget으로 업데이트) |
| [Topgrade](https://github.com/topgrade-rs/topgrade) 18.0.0 | 운영체제, 펌웨어, 개발 도구까지 명령 하나로 업데이트<br>macOS, BSD | 각 패키지 관리자의 업데이트 명령을 차례로 실행<br>프로그램별 목록 · 출처 연결 없음 |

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

PatchCrab은 [MIT 라이선스](LICENSE)를 따릅니다. 포함된 Pretendard 글꼴은 SIL OFL 1.1 라이선스([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt))를 따릅니다. 함께 배포하는 외부 라이브러리의 고지는 설치 폴더의 `licenses\THIRD-PARTY.txt`에 있습니다.
