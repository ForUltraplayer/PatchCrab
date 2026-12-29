# 바뀐 내용 / Changelog

버전 번호는 [유의적 버전](https://semver.org/lang/ko/)을 따릅니다. 릴리스 워크플로가 버전에 맞는 절을 릴리스 설명으로 씁니다.

## [Unreleased]

## [0.2.0-rc.1] - 2026-12-29

0.2.0의 시험 공개(pre-release)입니다. 일반 사용자 계정에서의 백그라운드 확인 예약 등록과, 게시한 릴리스를 받는 자체 업데이트는 아직 확인하는 중입니다.

- GitHub 주소로 저장소를 확인하고 새 프로그램을 설치합니다(`pcrab inspect`, `pcrab install`). 설치하기 전에 계획과 위험을 보여 주고, 설치하면 바로 목록에 등록합니다.
- 프로그램을 설치한 이유와 설치한 뒤 바꾼 설정을 기록합니다(`pcrab setup-log`).
- AI 에이전트가 따를 안내를 넣었습니다(`pcrab agent-guide`).
- PatchCrab이 스스로 업데이트합니다(`pcrab self-update`). 무설치 ZIP과 AppImage는 바꾸지 못하면 이전 파일로 되돌립니다. 저절로 업데이트하지는 않습니다.
- 정해진 간격으로 새 버전을 확인해 알립니다(`pcrab background`). 직접 켜기 전에는 꺼져 있습니다.
- 목록을 상태순, 이름순, 최근 설치 · 추가순으로 정렬합니다.
- 앱을 다시 켠 뒤에도 받던 파일을 이어받습니다.
- 설치에 실패하면 종료 코드와 설치 로그에서 이유를 찾아 알려 줍니다.
- 새 화면과 안내 문구는 한국어, 영어, 일본어로 표시합니다. 사용 안내(한국어, 영어)에 새 기능을 더했습니다.

시험판: Windows 11 ARM64, Linux(Ubuntu 24.04).

알려진 점

- `deb`로 설치한 0.2.0-rc.1은 정식판 0.2.0으로 스스로 업데이트하지 못합니다. Debian 패키지 규칙이 0.2.0-rc.1을 0.2.0보다 높은 버전으로 보기 때문입니다. 정식판이 나오면 `sudo apt-get install --allow-downgrades ./PatchCrab_0.2.0_linux_<x64 또는 arm64>.deb`로 설치하세요.
- 0.1.0은 스스로 업데이트하지 못하므로, 이 버전은 릴리스 페이지에서 받아 설치합니다.
- 코드 서명이 없어 Windows가 경고할 수 있습니다. 실행하기 전에 `SHA256SUMS.txt`와 비교하세요.
- GitHub CLI로 로그인하지 않으면 한 시간에 저장소 약 30개까지 확인할 수 있습니다.
- 영어와 일본어 번역은 원어민 검토를 받지 않았습니다.

This is a pre-release of 0.2.0. Registering the scheduled check on standard user accounts, and self-update from a published release, are still being verified.

- Checks a GitHub repository and installs its app (`pcrab inspect`, `pcrab install`). You see the plan and its risks first, and the app is added to your list right away.
- Keeps why an app was installed and what was set up afterwards (`pcrab setup-log`).
- Includes a guide for AI agents (`pcrab agent-guide`).
- PatchCrab can update itself (`pcrab self-update`). The portable ZIP and AppImage restore the previous files if replacing them fails. It never updates on its own.
- Can check for new versions on a schedule and notify you (`pcrab background`). Off until you turn it on.
- Sorts the list by status, by name, or by most recently installed or added.
- Resumes downloads after the app is restarted.
- Finds the reason for a failed install in its exit code and log.
- New screens and messages are available in English, Korean, and Japanese. The user guides (English and Korean) cover the new features.

Previews: Windows 11 ARM64 and Linux (Ubuntu 24.04).

Known issues

- A `deb` install of 0.2.0-rc.1 can't update itself to the final 0.2.0, because Debian package rules rank 0.2.0-rc.1 above 0.2.0. When 0.2.0 is out, install it with `sudo apt-get install --allow-downgrades ./PatchCrab_0.2.0_linux_<x64 or arm64>.deb`.
- 0.1.0 can't update itself, so download this version from the releases page.
- There is no code signature, so Windows may show a warning. Compare the file with `SHA256SUMS.txt` before you run it.
- Without signing in with GitHub CLI, about 30 repositories can be checked per hour.
- The English and Japanese translations haven't been reviewed by native speakers.

## [0.1.0]

처음 공개하는 버전입니다.

- GitHub 릴리스, 무설치 폴더, winget, npm, uv로 설치한 프로그램을 한 목록에서 보고 새 버전을 확인합니다. Linux에서는 apt, flatpak, snap을 함께 봅니다.
- 고른 프로그램만 계획을 확인한 뒤 업데이트합니다. 무설치 프로그램과 npm, uv 도구는 되돌릴 수 있습니다.
- 프로그램을 삭제하고, 실제로 없어졌는지 확인합니다.
- 같은 일을 하는 명령줄 도구 `pcrab`이 들어 있습니다.
- 한국어, 영어, 일본어로 표시합니다.

시험판: Windows 11 ARM64, Linux(Ubuntu 24.04).

알려진 점

- 코드 서명이 없어 Windows가 경고할 수 있습니다. 실행하기 전에 `SHA256SUMS.txt`와 비교하세요.
- PatchCrab 자신은 업데이트하지 않습니다. 새 버전은 릴리스 페이지에서 받아 설치합니다.
- GitHub CLI로 로그인하지 않으면 한 시간에 저장소 약 30개까지 확인할 수 있습니다.
- 영어와 일본어 번역은 원어민 검토를 받지 않았습니다.

First public version.

- Lists apps from GitHub releases, portable folders, winget, npm, and uv in one place and checks for new versions. On Linux, it also covers apt, flatpak, and snap.
- Updates only the apps you pick, after you review the plan. Portable apps and npm and uv tools can be rolled back.
- Uninstalls apps and checks that they are really gone.
- Includes `pcrab`, a command line tool that does the same things.
- Available in English, Korean, and Japanese.

Previews: Windows 11 ARM64 and Linux (Ubuntu 24.04).

Known issues

- There is no code signature, so Windows may show a warning. Compare the file with `SHA256SUMS.txt` before you run it.
- PatchCrab doesn't update itself. Download new versions from the releases page.
- Without signing in with GitHub CLI, about 30 repositories can be checked per hour.
- The English and Japanese translations haven't been reviewed by native speakers.
