# 바뀐 내용 / Changelog

버전 번호는 [유의적 버전](https://semver.org/lang/ko/)을 따릅니다. 릴리스 워크플로가 버전에 맞는 절을 릴리스 설명으로 씁니다.

## [Unreleased]

- 새 버전이 별도 항목으로 설치된 프로그램(Slicer, Unity Hub 등)을 성공으로 확인하고, 이전 버전이 남아 있으면 알려 줍니다.
- 연도를 두 자리로 적는 프로그램의 새 버전을 확인합니다(`26.4.1.0`과 `2026.4.1`).
- winget이 받는 크기와 단계를 보여 주고, 받는 중에는 취소할 수 있습니다. 다운로드가 거의 멈추면 알려 줍니다.
- 프로그램이 닫히지 않는 이유가 Windows 서비스이거나 다른 프로그램이 다시 실행하기 때문이면 그 이름을 알려 줍니다.
- 백신이 설치 파일을 막은 것을 구분하고, 다시 시도할 목록에서 뺍니다.
- 등록만 남고 파일이 없는 프로그램을 업데이트 대상에서 뺍니다.
- 새 버전을 확인하지 못한 항목에도 winget 로그를 남깁니다.
- `pcrab unlink --winget`이 winget의 자동 연결까지 끊습니다.
- 프로그램 상세에서 winget 연결을 해제하고 다시 쓸 수 있습니다.
- 파일이 없는 프로그램을 목록에 표시합니다. 새 버전이 따로 설치되면 새 항목으로 이동하거나 이전 버전을 삭제할 수 있습니다.
- GitHub 주소로 저장소를 확인하고 새 프로그램을 설치합니다(`pcrab inspect`, `pcrab install`). 설치하기 전에 계획과 위험을 보여 주고, 설치하면 바로 목록에 등록합니다.
- 프로그램을 설치한 이유와 설치한 뒤 바꾼 설정을 기록합니다(`pcrab setup-log`).
- AI 에이전트가 따를 안내를 넣었습니다(`pcrab agent-guide`).
- PatchCrab이 스스로 업데이트합니다(`pcrab self-update`). 실패하면 이전 파일로 되돌립니다.
- 정해진 간격으로 새 버전을 확인해 알립니다(`pcrab background`). 직접 켜기 전에는 꺼져 있습니다.
- 앱을 다시 켠 뒤에도 받던 파일을 이어받습니다.
- 설치에 실패하면 종료 코드와 설치 로그에서 이유를 찾아 알려 줍니다.

- Confirms updates that install the new version as a separate entry, such as Slicer and Unity Hub, and tells you when the old version is still there.
- Confirms new versions that write the year with two digits (`26.4.1.0` and `2026.4.1`).
- Shows winget download size and progress, lets you cancel during the download, and tells you when a download has almost stopped.
- Names the Windows service or the other app that keeps an app running.
- Recognizes installers blocked by antivirus and leaves them out of retries.
- Stops offering updates for apps that are registered but whose files are gone.
- Keeps the winget log for updates it couldn't confirm.
- `pcrab unlink --winget` now also turns off automatic winget matches.
- You can unlink winget, or use it again, from an app's details.
- Marks apps whose files are missing. After a separate install, you can jump to the new entry or uninstall the old version.
- Checks a GitHub repository and installs its app (`pcrab inspect`, `pcrab install`). You see the plan and its risks first, and the app is added to your list right away.
- Keeps why an app was installed and what was set up afterwards (`pcrab setup-log`).
- Includes a guide for AI agents (`pcrab agent-guide`).
- PatchCrab can update itself (`pcrab self-update`) and restores the previous files if that fails.
- Can check for new versions on a schedule and notify you (`pcrab background`). Off until you turn it on.
- Resumes downloads after the app is restarted.
- Finds the reason for a failed install in its exit code and log.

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
