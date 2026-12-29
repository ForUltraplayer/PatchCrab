<p align="center">
  <img src="src-tauri/icons/icon.png" alt="PatchCrab" width="96" height="96">
</p>

<h1 align="center">PatchCrab</h1>

<p align="center">
  <strong>어디서 받았는지 잊은 프로그램까지 한 목록에서 관리하는 Windows와 Linux용 업데이트 도구</strong>
</p>

<p align="center">
  <a href="https://github.com/ForUltraplayer/PatchCrab/releases/latest"><img src="https://img.shields.io/github/v/release/ForUltraplayer/PatchCrab?label=Release" alt="최신 릴리스"></a>
  <img src="https://img.shields.io/badge/Windows-10%2F11%20x64-0078D4" alt="Windows 10/11 x64">
  <img src="https://img.shields.io/badge/ARM64-Windows%2011%20%EC%8B%9C%ED%97%98%ED%8C%90-lightgrey" alt="Windows 11 ARM64 시험판">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%2024.04%20%EC%8B%9C%ED%97%98%ED%8C%90-lightgrey" alt="Linux(Ubuntu 24.04) 시험판">
  <img src="https://img.shields.io/badge/Built%20with-Tauri%20v2%20%C2%B7%20Rust-orange" alt="Tauri v2 · Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue" alt="MIT License"></a>
</p>

<p align="center">
  한국어 · <a href="README.en.md">English</a><br>
  <a href="#동작-방식과-보호-장치">동작 방식</a> ·
  <a href="#주요-기능">주요 기능</a> ·
  <a href="#설치">설치</a> ·
  <a href="#빠른-시작">빠른 시작</a> ·
  <a href="#활용-예시">활용 예시</a> ·
  <a href="#세부-안내">세부 안내</a> ·
  <a href="#자세한-문서">문서</a>
</p>

---

GitHub에서 직접 받은 프로그램, 압축만 풀어 쓰는 무설치 프로그램, npm이나 uv로 설치한 도구는 새 버전이 나와도 챙기기 어렵습니다. PatchCrab(패치크랩)은 이런 프로그램을 winget 패키지(Linux에서는 apt, flatpak, snap)와 한 목록에 모아 새 버전을 확인하고, 사용자가 고른 항목만 계획을 검토한 뒤 업데이트합니다.

한국어, 영어, 일본어를 지원하며 데스크톱 앱과 `pcrab` CLI에서 같은 기능을 쓸 수 있습니다.

![업데이트할 프로그램의 목록과 상세 화면](docs/preview.png)

## 동작 방식과 보호 장치

PatchCrab은 사용자 확인 없이 파일을 바꾸거나 실행하지 않습니다.

- **실행 전 계획 확인**: 업데이트, 새 프로그램 설치, 삭제 모두 먼저 계획을 보여 줍니다. 기존 버전을 먼저 지우는지, 관리자 권한이 필요한지, 실행 중인 프로그램이나 멈춰야 하는 서비스가 있는지, 해시와 서명을 검증할 수 있는지를 확인한 뒤 실행합니다. CLI에서도 `--plan <계획 ID> --yes`를 함께 지정해야 실제 작업이 시작됩니다.
- **백업 후 교체와 되돌리기**: 무설치 프로그램은 업데이트나 이전 버전 전환 전에 기존 파일을 백업하고 실패하면 바뀐 부분만 복원합니다. npm과 uv 도구는 이전 버전을 다시 설치해 되돌릴 수 있으며 설치 파일, winget, apt처럼 되돌릴 수 없는 업데이트는 시작 전에 미리 표시합니다.
- **저장소 번호 재검증과 태그 위변조 차단**: `GitHub 둘러보기`에서 설치할 때는 목록의 주소를 그대로 믿지 않고 GitHub에서 저장소 번호(ID)까지 다시 확인합니다. 저장소가 삭제된 뒤 같은 이름으로 다시 만들어지면 소유자 변경과 같게 경고합니다. 링크나 `--tag`, `--to`에 적은 태그가 다른 저장소나 다른 릴리스를 가리키지 못하도록 막습니다.
- **자동 업데이트와 사용 통계 수집 없음**: 기본 설정에서는 예약 실행이 꺼져 있어 창을 닫으면 모든 작업이 종료됩니다. 설정에서 `백그라운드에서 업데이트 확인`을 켜더라도 정한 간격(6~168시간)마다 새 버전을 확인해 알리기만 하며 상시 실행되는 프로세스는 두지 않습니다. 별도 수집 서버가 없어 사용 통계나 전체 설치 목록을 외부로 보내지 않으며 브라우저 다운로드 기록과 방문 기록도 읽지 않습니다. GitHub CLI(`gh`) 토큰도 메모리에서만 사용합니다.
- **간섭하지 않는 범위**: 게임, 안티치트가 포함된 프로그램, Windows 구성 요소, 드라이버, 실행 환경은 자동으로 닫지 않습니다. `보안 수정` 표시는 받을 수 있는 업데이트로 해결되는 확인된 취약점이 있을 때만 나타나며 표시가 없다고 취약점이 없다는 뜻은 아닙니다.

어느 서비스에 어떤 값을 언제 보내는지는 [보안 자료와 외부 전송 값](docs/security-data.md)에서 확인할 수 있습니다.

## 주요 기능

- **한 목록에서 통합 확인과 근거 기반 연결**: 설치 기록, winget, 무설치 폴더, npm, uv(Linux에서는 apt, flatpak, snap)를 한 목록에 모읍니다. 설치 정보와 파일 다운로드 출처가 정확히 일치할 때만 GitHub 저장소나 winget 패키지에 연결하며 이름만 비슷한 항목은 확인용 후보로만 보여 줍니다. GitHub 저장소를 직접 연결하면 그 저장소 기준으로 새 버전을 확인합니다. 이름이 같은 다른 제작자의 winget 패키지가 있더라도 그 버전으로 업데이트를 권하지 않습니다.
- **`GitHub 둘러보기`와 `링크로 설치`**: 창 상단의 `설치된 프로그램`과 `GitHub 둘러보기`를 오가며 새 프로그램을 찾아 설치할 수 있습니다. `GitHub 둘러보기`는 `인기 급상승`, `새 릴리스`, `인기` 목록을 이 화면을 열 때만 새로 받아 보여 줍니다. 새 목록을 받지 못해도 앱에 들어 있는 기본 목록을 볼 수 있고 제작자가 올린 번역 README 링크도 함께 표시합니다. 목록을 받지 못한 상태에서도 `링크로 설치` 버튼으로 저장소 주소를 직접 넣어 설치할 수 있으며 설치한 이유와 이후 바꾼 설정도 프로그램별로 기록해 둘 수 있습니다.
- **배포 파일 자동 판별과 설치 파일 재확인**: 이 PC의 운영체제와 CPU(`arm-64`, `x86-64` 포함)에 맞는 배포 파일을 골라 줍니다. 같은 이름의 `.exe`와 `.zip`이 함께 있으면 `.zip`을 우선 추천하고 ARM64용 파일을 x64 PC에 권하지 않습니다. 무설치 파일로 보고 받은 `.exe`가 실제 설치 파일이면 바로 실행하지 않습니다. 설치 파일로 진행하는 계획을 다시 보여 주고 사용자가 확인한 뒤에만 실행해 목록에 등록합니다.
- **원하는 릴리스 선택과 버전 고정**: 최신이 아닌 릴리스도 골라 설치하거나 바꿀 수 있으며(`pcrab releases`, `pcrab install --tag`, `pcrab update --to`) 시험판은 포함하도록 고른 경우에만 목록에 나옵니다. 태그는 적은 그대로만 찾고 앞의 `v`만 다른 태그가 있으면 안내합니다. 무설치 프로그램은 백업한 뒤 이전 버전으로도 바꿀 수 있습니다. 설치 파일이나 `.deb` 패키지는 먼저 삭제한 뒤 이전 버전을 설치해야 하며, 이전 버전을 설치한 뒤에도 더 새 버전이 있으면 업데이트 가능으로 표시합니다. 지금 버전을 유지하고 싶으면 `버전 고정`(`pcrab pin`, 해제는 `--undo`)으로 업데이트를 막아 둘 수 있습니다. 고정한 동안에도 새 버전에 `보안 수정`이 포함되면 놓치지 않고 알려 줍니다.
- **GitHub 요청 절약과 저장소 변경 추적**: 저장소 기본 정보는 24시간 동안 다시 묻지 않아 GitHub API 요청을 줄입니다. 다만 설치나 업데이트 계획을 만들 때는 항상 GitHub에서 최신 상태를 다시 확인합니다. 저장소의 소유자나 이름이 바뀌거나 삭제된 뒤 같은 이름으로 다시 만들어진 경우도 함께 알립니다.
- **앱과 같은 `pcrab` CLI와 AI 에이전트 지원**: 데스크톱 앱과 같은 기능을 터미널에서도 그대로 쓸 수 있습니다. `pcrab`은 모든 명령에서 `--json` 출력과 구조화된 종료 코드를 지원하고 `pcrab agent-guide`로 AI 에이전트용 안내를 출력합니다.

## 설치

[릴리스 페이지](https://github.com/ForUltraplayer/PatchCrab/releases/latest)에서 PC에 맞는 파일 하나를 받습니다. 설치 파일, 무설치 ZIP, `.deb` 패키지에는 앱과 `pcrab` CLI가 함께 들어 있으며 AppImage에는 앱만 포함됩니다. 각 릴리스에는 무결성 확인용 `SHA256SUMS.txt`도 함께 올라갑니다.

| 환경 | 파일 | 비고 |
|---|---|---|
| Windows 10 · 11 (x64) | `PatchCrab_<버전>_windows_x64-setup.exe` | 대부분의 PC, 현재 사용자용 설치(관리자 권한 불필요) |
| Windows 10 · 11 (x64, 무설치) | `PatchCrab_<버전>_windows_x64_portable.zip` | 압축 해제 후 `patchcrab-desktop.exe` 실행 |
| Windows 11 (ARM64, 시험판) | `PatchCrab_<버전>_windows_arm64-setup.exe`, `_portable.zip` | 설치 파일 또는 무설치 ZIP |
| Ubuntu 24.04 이상 (x64 · ARM64, 시험판) | `PatchCrab_<버전>_linux_<x64 또는 arm64>.deb` | `sudo apt install ./<파일>` |
| Ubuntu 24.04 이상 (무설치, 시험판) | `PatchCrab_<버전>_linux_<x64 또는 arm64>.AppImage` | 실행 권한 부여 후 실행(앱만 포함) |

Windows ARM64와 Linux는 시험판입니다. 자세한 검증 현황은 [시험판의 확인 범위](docs/guide.md#시험판의-확인-범위)를 참고하세요.

- **CLI와 WebView2**: Windows 설치 파일은 `pcrab`을 PATH에 추가할지 묻고(`.deb` 패키지는 `/usr/bin/pcrab`에 설치) WebView2 런타임이 없는 PC에서만 Microsoft에서 받아 설치합니다. Windows 11과 대부분의 Windows 10에는 이미 설치되어 있습니다.
- **PatchCrab 업데이트**: 0.2.0부터는 설정의 `PatchCrab 업데이트 확인`이나 `pcrab self-update`로 직접 업데이트할 수 있습니다. 0.1.0은 자체 업데이트를 지원하지 않으므로 릴리스 페이지에서 새 파일을 받아 설치하세요.
- **제거**: 프로그램을 제거해도 삭제 옵션을 따로 고르지 않으면 설정, 기록, 백업은 그대로 남습니다.

아래 크기, 속도, 메모리 수치는 개발 PC(Windows 11 x64, Ryzen 7 9800X3D, 프로그램 234개)에서 5번 측정한 중앙값입니다.

| 항목 | 결과 |
|---|---|
| 설치 파일 크기 | 약 12 MB |
| 앱 시작(목록 준비까지) | 0.6초 |
| 전용 메모리(WebView2 포함) | 약 116 MB (프로세스별 공유 메모리 합산 시 약 430 MB) |
| 처음 확인(GitHub 로그인) | 21초 |
| 전체 다시 확인(GitHub 로그인, 연결 저장소 35개) | 9초 |

### Windows에서 보안 경고가 뜰 때

PatchCrab은 아직 코드 서명이 없어 `알 수 없는 게시자`로 표시되거나 Microsoft Defender SmartScreen 경고가 뜰 수 있습니다. 경고를 끄지 말고 실행 전에 파일을 직접 검증하세요.

1. 파일은 위 [릴리스 페이지](https://github.com/ForUltraplayer/PatchCrab/releases/latest)에서만 받습니다.
2. 같은 릴리스의 `SHA256SUMS.txt` 값과 받은 파일의 SHA-256 해시를 비교합니다. 값이 다르면 실행하지 말고 바로 지우세요.

   ```powershell
   # Windows (PowerShell)
   Get-FileHash .\PatchCrab_<버전>_windows_x64-setup.exe
   ```

   ```bash
   # Linux
   sha256sum -c --ignore-missing SHA256SUMS.txt
   ```

3. (선택) GitHub CLI(`gh`)가 있다면 이 저장소의 GitHub Actions에서 빌드한 파일인지 출처 증명(attestation)도 확인할 수 있습니다.

   ```powershell
   gh attestation verify .\PatchCrab_<버전>_windows_x64-setup.exe --repo ForUltraplayer/PatchCrab
   ```

값이 일치하면 릴리스에 올라온 원본 파일 그대로라는 뜻이지만 프로그램에 결함이나 문제가 없다는 보증은 아닙니다.

## 빠른 시작

### 데스크톱 앱

1. PatchCrab을 열고 상단의 `업데이트 확인`을 누릅니다. 처음 실행할 때는 전체 프로그램 목록을 만드는 과정이 포함되어 다음보다 시간이 더 걸립니다.
2. `업데이트 있음` 목록에서 올릴 프로그램을 체크한 뒤 `선택한 프로그램 업데이트`를 누릅니다.
3. 업데이트 방식, 배포 파일, 검증 수단, 되돌리기 가능 여부를 확인한 뒤 실행합니다.
4. 새 프로그램을 찾으려면 창 상단의 `GitHub 둘러보기`로 이동하거나 `링크로 설치`에 저장소 주소를 입력합니다.
5. 자동으로 연결되지 않은 프로그램은 상세 화면에서 저장소 후보나 winget ID를 찾아 확정할 수 있습니다. 찾지 못한 무설치 프로그램은 앱 창에 파일이나 폴더를 끌어다 놓아 등록하세요.

GitHub에서 받은 프로그램이 약 30개를 넘는다면 먼저 [GitHub CLI](https://cli.github.com)로 `gh auth login`을 실행해 두는 편이 좋습니다. 로그인하지 않으면 시간당 60번 요청 한도 때문에 처음에는 약 30개, 24시간 안에 다시 확인할 때는 약 60개까지 조회할 수 있습니다.

### 터미널 (`pcrab` CLI)

```powershell
pcrab check                                # 새 버전 확인
pcrab list --outdated                      # 업데이트가 있는 프로그램만 조회
pcrab update <ID>                          # 실행하지 않고 업데이트 계획만 발급
pcrab update <ID> --plan <계획 ID> --yes   # 확인한 계획대로 실행
```

## 활용 예시

### GitHub에서 새 프로그램 찾아 설치하기

```powershell
# 인기 목록이나 검색어로 프로그램 찾기 (GitHub API 요청 한도를 쓰지 않음)
pcrab discover --feed popular --category media
pcrab discover --query clipboard --platform windows

# 설치 전 저장소 상태, 배포 파일, 검증 수단 확인 (저장소 번호 재검증)
pcrab inspect owner/repo --repo-id 123456789

# 설치 계획 발급(실행 안 함) 후 확인한 계획 ID로 설치
pcrab install owner/repo --repo-id 123456789 --reason "클립보드 기록 관리용"
pcrab install owner/repo --plan <계획 ID> --yes
```

### 원하는 릴리스 설치, 이전 버전 전환, 버전 고정

```powershell
# 저장소나 설치된 프로그램의 릴리스 목록 조회 (시험판 포함은 --prerelease)
pcrab releases owner/repo
pcrab releases <ID> --prerelease

# 특정 태그로 설치하고 그 버전에 고정
pcrab install owner/repo --tag v1.4.0 --pin
pcrab install owner/repo --plan <계획 ID> --yes

# 설치된 무설치 프로그램을 이전 버전으로 바꾸고 고정
pcrab update <ID> --to v1.4.0 --pin
pcrab update <ID> --plan <계획 ID> --yes --allow-downgrade

# 지금 설치된 버전에 고정하거나 해제
pcrab pin <ID> --reason "2.0에서 플러그인 호환 문제"
pcrab pin <ID> --undo
```

### 정기 확인 알림과 자체 업데이트

```powershell
# 24시간마다 새 버전만 확인해 알림 (6~168시간, 기본은 꺼짐)
pcrab background on --interval-hours 24
pcrab background status
pcrab background off

# PatchCrab 자체 업데이트 (0.2.0 이상)
pcrab self-update
pcrab self-update --plan <계획 ID> --yes
```

### Linux(Ubuntu)에서 apt 목록 갱신 후 확인

```bash
# apt 패키지 목록만 새로 받기 (sudo 비밀번호 필요, 프로그램은 바꾸지 않음)
pcrab refresh-index
pcrab check
pcrab list --source apt --outdated
```

## 세부 안내

<details>
<summary><strong>전체 CLI 명령어 요약</strong></summary>

모든 명령에서 `--json`(JSON 출력)과 `--lang <ko|en|ja>`(표시 언어 지정) 전역 옵션을 쓸 수 있습니다. 전체 옵션, 종료 코드, JSON 스키마는 [CLI 레퍼런스](docs/cli.md)에 정리되어 있습니다.

| 분류 | 명령어 | 설명 |
|---|---|---|
| 조회와 목록 | `scan`, `check`, `refresh-index`(Linux), `list`, `show`, `history` | 프로그램 탐색, 새 버전과 보안 자료 확인, 조건별 목록 조회, 상세 정보와 이력 조회 |
| 탐색과 설치 | `discover`, `inspect`, `install`, `releases`, `setup-log` | GitHub 목록 탐색, 설치 전 저장소 확인, 계획 기반 설치, 릴리스 목록 조회, 설치 이유와 설정 기록 |
| 업데이트와 버전 | `update`, `pin`, `skip`, `ignore`, `rollback`, `backups`, `uninstall` | 계획 기반 업데이트와 버전 전환, 버전 고정과 해제, 특정 버전 건너뛰기, 무시, 백업 복원, 백업 정리, 삭제 |
| 출처와 정리 | `suggest`, `link`, `unlink`, `register`, `unregister`, `dirs`, `protect`, `risk`, `note`, `origin-hide`, `received-show` | 저장소와 winget 후보 검색, 수동 연결과 해제, 무설치 프로그램 등록과 폴더 관리, 덮어쓰기 방지, 영향 등급과 메모 관리 |
| 앱 관리와 진단 | `self-update`, `background`, `diagnose`, `agent-guide` | PatchCrab 자체 업데이트, 백그라운드 확인 알림 설정, 제보용 진단 파일 생성, AI 에이전트용 안내 출력 |

</details>

<details>
<summary><strong>지원 출처와 매칭 · 되돌리기 규칙</strong></summary>

- **Windows 지원 출처**: HKLM(64비트, 32비트)과 HKCU 설치 기록, winget 패키지, `%LOCALAPPDATA%\Programs`와 사용자 지정 무설치 폴더, npm 전역 도구, uv 도구. 같은 프로그램이 winget과 GitHub 양쪽에 있으면 한 행으로 합칩니다.
- **Linux 지원 출처 (시험판)**: 직접 설치한 apt, flatpak, snap 패키지(배포판 기본 패키지 제외), 무설치 폴더의 AppImage와 압축 파일 및 단일 실행 파일, GitHub 저장소에 연결한 `.deb` 패키지, npm과 uv 도구.
- **출처 연결 규칙**: 설치 정보 URL, 제작자 URL, NTFS `Zone.Identifier`, 다운로드 폴더 압축 파일 출처가 정확히 맞을 때만 자동 연결합니다. 이름만 비슷한 저장소는 후보로만 제시합니다. GitHub 저장소를 직접 연결하면 제작자가 다른 winget 패키지는 쓰지 않으며 상세 화면의 `winget 다시 사용`으로 되돌릴 수 있습니다.
- **버전 보정**: 버전 정보가 없는 무설치 파일은 연결된 저장소 릴리스 파일과 SHA-256이 같을 때 그 버전으로 판정합니다. 자체 업데이트 앱의 설치 기록이 낡은 경우에는 실행 파일 버전과 제품 정보를 대조해 `최신`이나 `확인 필요`로 표시합니다.
- **되돌리기 범위**: 무설치 프로그램은 백업으로 복원하고 npm과 uv 도구는 이전 버전을 다시 설치합니다. Linux에서는 flatpak을 이전 커밋으로, snap을 이전 리비전으로 되돌릴 수 있습니다. 설치 파일, winget, apt, `.deb` 패키지는 되돌릴 수 없습니다.

</details>

<details>
<summary><strong>알려진 제한사항 (v0.3.0)</strong></summary>

- **시험판 플랫폼**: Windows 11 ARM64와 Linux(Ubuntu 24.04 x64, ARM64)는 시험판입니다. 확인한 범위와 확인하지 못한 범위는 [시험판의 확인 범위](docs/guide.md#시험판의-확인-범위)에 적어 두었습니다.
- **0.1.0에서 업그레이드**: 0.1.0은 자체 업데이트를 지원하지 않으므로 0.3.0은 릴리스 페이지에서 직접 받아 설치해야 합니다.
- **0.2.0 이하와 설정 공유 주의**: 버전 고정을 모르는 0.2.0 이하의 PatchCrab으로 설정을 저장하면 고정해 둔 버전 정보가 없어집니다.
- **코드 서명 없음**: 코드 서명이 없어 Windows에서 경고가 뜰 수 있습니다. 실행 전에 `SHA256SUMS.txt`와 `gh attestation verify`로 파일을 확인하세요.
- **GitHub 요청 한도**: GitHub CLI로 로그인하지 않으면 처음에는 한 시간에 저장소 약 30개, 24시간 안에 다시 확인할 때는 약 60개까지 확인할 수 있습니다.
- **이전 버전 전환 제한**: 무설치 프로그램만 백업 후 이전 버전으로 바로 바꿀 수 있습니다. 설치 파일이나 `.deb` 패키지로 설치한 프로그램은 먼저 삭제한 뒤 이전 릴리스를 설치해야 합니다. 이전 버전은 새 버전에서 저장한 설정이나 데이터를 열지 못할 수도 있습니다.
- **`GitHub 둘러보기` 목록**: 공개 저장소 [patchcrab-catalog](https://github.com/ForUltraplayer/patchcrab-catalog)의 공개 정보로 만들며 목록에 있다고 배포 파일을 사전 확인했다는 뜻은 아닙니다. 설치 창의 검증 수단과 주의 문구를 읽고 결정하세요.
- **번역 검수**: 영어와 일본어 번역은 아직 원어민 검토를 받지 않았습니다.

그 밖의 세부 한계는 [사용 안내](docs/guide.md#한계)와 [보안 자료와 외부 전송 값](docs/security-data.md#한계와-주의)에서 볼 수 있습니다.

</details>

<details>
<summary><strong>자주 묻는 질문</strong></summary>

- **Mac은요?**
  돈이 없어서 Mac이 없고, Mac이 없어서 아직 만들지 못했습니다. Mac에서 직접 테스트를 도와주실 분이 있다면 이슈로 알려 주세요.
- **GitHub 요청 한도에 도달했다고 나옵니다.**
  로그인하지 않으면 GitHub 요청이 한 시간에 60번으로 제한되어 처음에는 약 30개만 조회할 수 있습니다. 저장소 정보는 24시간 동안 다시 묻지 않으므로 그 안에 다시 확인하면 약 60개까지 늘어납니다. 나머지는 한도가 풀린 뒤 다음 확인에서 먼저 처리합니다. [GitHub CLI](https://cli.github.com)를 설치하고 `gh auth login`으로 로그인하면 시간당 5,000번으로 늘어납니다.
- **winget이 없어도 쓸 수 있나요?**
  네, 쓸 수 있습니다. 다만 winget에 등록된 프로그램의 새 버전은 확인하지 못합니다. winget은 Microsoft Store의 `앱 설치 관리자`에 들어 있습니다.
- **목록에 있는데 새 버전을 알려 주지 않는 프로그램이 있습니다.**
  출처가 확실하지 않으면 추측해서 연결하지 않기 때문입니다. 상세 화면에서 GitHub 저장소를 연결하거나 winget ID를 확정해 주세요.
- **업데이트가 실패했습니다.**
  PatchCrab의 문제로 보이면 실패 화면에서 `문제 정보 복사`를 눌러 [버그 제보](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=bug.yml)에 붙여 넣어 주세요. 필요하면 `진단 파일 저장`으로 만든 ZIP도 첨부할 수 있습니다. 이 ZIP 파일은 PC에만 저장하며 자동으로 보내지 않습니다.

</details>

<details>
<summary><strong>비슷한 도구와 비교</strong></summary>

2026-12-26에 각 도구의 공식 문서와 소스에서 확인한 내용이며 직접 설치해 비교하지는 않았습니다. '없음'은 그 범위에서 찾지 못했다는 뜻입니다.

| 도구(확인한 버전) | 그 도구가 나은 경우 | PatchCrab과 다른 점 |
|---|---|---|
| [Komi Store](https://github.com/komi-store/komi-store) 1.9.4 (이전 이름 GitHub Store) | GitHub, Codeberg, Forgejo의 새 앱 찾아보기와 설치<br>Android, macOS | 설치된 앱 추적은 Android판에만 있음<br>데스크톱판은 설치 파일을 운영체제에 넘기고 기록을 남기지 않음<br>winget과 npm 연동, CLI 없음 |
| [UniGetUI](https://github.com/Devolutions/UniGetUI) 2027.1.0 | winget, Scoop, Chocolatey 등에서 새 프로그램 설치<br>예약 자동 업데이트, 새 PC로 목록 이전 | 패키지 관리자 밖 무설치 프로그램의 GitHub 연결 없음 |
| [winget](https://github.com/microsoft/winget-cli) 1.30.320 | 명령 하나로 winget 패키지 설치와 업데이트<br>파일로 PC 구성 이전, 회사 정책 관리 | winget 패키지만 업데이트(PatchCrab도 winget 패키지는 winget으로 업데이트) |
| [Topgrade](https://github.com/topgrade-rs/topgrade) 18.0.0 | 운영체제, 펌웨어, 개발 도구까지 명령 하나로 업데이트<br>macOS, BSD | 각 패키지 관리자의 업데이트 명령을 차례로 실행<br>프로그램별 목록과 출처 연결 없음 |

</details>

<details>
<summary><strong>소스에서 빌드하기</strong></summary>

Rust 1.97 이상(edition 2024), Node.js 20 이상(`npm test`와 `npm run check:screens`는 22.18 이상), Windows에서는 WebView2 런타임이 필요합니다.

```powershell
# Windows: 의존성 설치, 프런트엔드 빌드, 워크스페이스 빌드
npm install --no-audit --no-fund
npm run build
cargo build --workspace

# 현재 PC용 배포 파일 생성 (release 폴더에 출력)
npm run package
```

Linux(Ubuntu 24.04)에서는 먼저 개발 패키지를 설치한 뒤 빌드합니다.

```bash
sudo apt install build-essential curl file libssl-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf xdg-utils
npm install --no-audit --no-fund
npm run build
npm run package
```

ARM64 빌드, 자동 테스트, 화면 점검, 번역 검증 절차는 [참여 안내](CONTRIBUTING.md#소스에서-빌드)에 자세히 나와 있습니다.

</details>

## 자세한 문서

| 문서 | 내용 |
|---|---|
| [사용 안내](docs/guide.md) | 화면별 사용 방법, 전체 기능, 저장 위치, 시험판의 확인 범위, 한계 |
| [CLI 레퍼런스](docs/cli.md) | 전체 명령과 옵션, 종료 코드, JSON 형식, AI 에이전트 작업 순서 |
| [보안 자료와 외부 전송 값](docs/security-data.md) | 조회하는 보안 자료, 외부로 보내는 값, 로컬 로그와 진단 파일 |
| [기술 구성과 상세 동작](docs/design.md) | 기술 구성과 대안 검토, 기능별 판정 기준 |
| [용어집](docs/glossary.md) | 한국어, 영어, 일본어 용어 기준 |
| [바뀐 내용](CHANGELOG.md) · [참여 안내](CONTRIBUTING.md) · [보안 제보](SECURITY.md) | 버전별 변경 내역, 버그 제보와 번역 및 빌드, 취약점 비공개 제보 |

## 라이선스

PatchCrab은 [MIT 라이선스](LICENSE)를 따릅니다. 앱에 포함된 Pretendard 글꼴은 SIL OFL 1.1 라이선스([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt))를 따릅니다. 함께 배포하는 외부 라이브러리의 고지는 설치 폴더의 `licenses\THIRD-PARTY.txt`에 있습니다.
