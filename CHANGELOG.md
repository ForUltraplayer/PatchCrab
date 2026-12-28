# 바뀐 내용 / Changelog

버전 번호는 [유의적 버전](https://semver.org/lang/ko/)을 따릅니다. 릴리스 워크플로가 버전에 맞는 절을 릴리스 설명으로 씁니다.

## [Unreleased]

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
