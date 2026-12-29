# 바뀐 내용 / Changelog

버전 번호는 [유의적 버전](https://semver.org/lang/ko/)을 따릅니다. 릴리스 워크플로가 버전에 맞는 절을 릴리스 설명으로 씁니다.

## [Unreleased]

## [0.3.0] - 2026-12-30

0.3.0 정식 버전입니다. GitHub의 프로그램을 둘러보고, 원하는 버전을 골라 설치하거나 지금 버전에 고정할 수 있습니다.

- `GitHub 둘러보기`에서 프로그램을 인기 급상승, 새 릴리스, 인기로 나누어 보고 설치합니다(`pcrab discover`). 목록은 이 화면을 열 때만 받으며, 설치할 때는 저장소 번호까지 GitHub에서 다시 확인합니다. 새 목록을 받지 못해도 앱에 들어 있는 목록을 볼 수 있고, 제작자가 올린 번역 README가 목록에 있으면 그 링크도 보여 줍니다.
- 최신이 아닌 릴리스를 골라 설치하거나 바꿉니다(`pcrab releases`, `pcrab install --tag`, `pcrab update --to`). 시험판은 포함하도록 고를 때만 목록에 나옵니다. 무설치 프로그램은 백업한 뒤 이전 버전으로도 바꿀 수 있습니다. 설치 파일이나 `.deb`로 설치한 프로그램은 먼저 삭제한 뒤 이전 버전을 설치해야 합니다.
- 프로그램을 한 버전에 고정합니다(`pcrab pin`, 해제는 `--undo`). 고정한 동안에는 업데이트하지 않지만 보안 수정이 나오면 알립니다.
- 저장소 정보를 24시간 동안 다시 묻지 않아 GitHub 요청이 줄었습니다. 업데이트나 설치 계획을 만들 때는 항상 다시 확인합니다.
- 저장소를 지우고 같은 이름으로 다시 만들면 소유자가 바뀐 것과 같게 알립니다.
- 태그는 적은 그대로만 찾습니다. 앞의 `v`만 다른 태그가 있으면 알려 줍니다.
- 이전 버전을 설치한 뒤에도 새 버전이 있으면 업데이트할 수 있다고 표시합니다.
- 화면 위의 `설치된 프로그램`과 `GitHub 둘러보기`로 화면을 바꿉니다.
- 주소로 설치하는 단추를 `GitHub 둘러보기` 화면으로 옮기고 이름을 `링크로 설치`로 바꿨습니다. 목록을 받지 못해도 쓸 수 있습니다.
- 무설치 파일로 보고 받은 `.exe`가 설치 파일이면 설치 파일로 설치하는 계획을 다시 보여 주고, 확인하면 실행해 목록에 등록합니다. 확인하기 전에는 실행하지 않습니다.
- 이름이 같은 `.exe`와 `.zip`이 함께 있으면 `.zip`을 추천합니다.
- 파일 이름의 `arm-64`와 `x86-64`를 CPU 종류로 읽습니다. ARM64용 파일을 x64 PC에 권하지 않습니다.
- 링크나 `--tag`, `--to`에 적은 태그로 다른 저장소나 다른 릴리스를 가리킬 수 없게 했습니다.
- 같은 GitHub 저장소를 다시 연결하면 지금 있는 저장소를 새로 확인하고, 소유자가 바뀌었다는 이전 알림을 지웁니다.
- GitHub 저장소를 직접 연결하면 그 저장소로 새 버전을 확인합니다. winget이 이름이 같은 다른 제작자의 패키지를 이어 두었어도 그 버전으로 업데이트하라고 하지 않습니다.

시험판: Windows 11 ARM64, Linux(Ubuntu 24.04).

알려진 점

- 0.1.0은 스스로 업데이트하지 못하므로, 0.3.0은 릴리스 페이지에서 받아 설치합니다.
- 버전 고정을 모르는 0.2.0 이하의 PatchCrab으로 설정을 저장하면 고정이 없어집니다.
- 코드 서명이 없어 Windows가 경고할 수 있습니다. 실행하기 전에 `SHA256SUMS.txt`와 비교하세요.
- GitHub CLI로 로그인하지 않으면 처음에는 한 시간에 저장소 약 30개, 24시간 안에 다시 확인할 때는 약 60개까지 확인할 수 있습니다.
- 영어와 일본어 번역은 원어민 검토를 받지 않았습니다.

The final 0.3.0 release. You can browse apps on GitHub, and pick which release to install or pin the version you have.

- `Browse GitHub` lists apps as trending, newly released, and popular, and installs them (`pcrab discover`). The list is downloaded only when you open it, and the repository ID is checked again on GitHub before installing. If a new list can't be downloaded, you still see the one bundled with the app. When the list has an author's translated README, you get a link to it.
- Install or switch to a release other than the latest (`pcrab releases`, `pcrab install --tag`, `pcrab update --to`). Pre-releases are listed only when you choose to include them. Portable apps can also go back to an earlier version after a backup. Apps installed with an installer or a `.deb` have to be uninstalled before you install an earlier version.
- Pin an app to a version (`pcrab pin`, undo with `--undo`). It isn't updated while pinned, but you're still told about security fixes.
- Repository details aren't requested again for 24 hours, so fewer GitHub requests are made. Plans for updating or installing always check again.
- A repository that was deleted and recreated under the same name is reported like a change of owner.
- A tag is matched exactly as written. If only a tag that differs by a leading `v` exists, you're told.
- After you install an earlier version, a newer one is still shown as an available update.
- Switch between `Installed` and `Browse GitHub` at the top of the window.
- The button for installing from an address moved to `Browse GitHub` and is now `Install from link`. It works even if the list can't be downloaded.
- If a `.exe` downloaded as a portable app turns out to be an installer, you see a new plan for installing it, and it runs and is added to your list only after you confirm.
- When a release has a `.exe` and a `.zip` with the same name, the `.zip` is recommended.
- `arm-64` and `x86-64` in file names are read as CPU types, so ARM64 files aren't recommended on x64 PCs.
- A tag written in a link, `--tag`, or `--to` can no longer point to another repository or release.
- Linking the same GitHub repository again checks the current repository and clears the earlier owner change notice.
- When you link a GitHub repository yourself, new versions are checked there. A winget package with the same name from another publisher no longer asks you to update to its version.

Previews: Windows 11 ARM64 and Linux (Ubuntu 24.04).

Known issues

- 0.1.0 can't update itself, so download 0.3.0 from the releases page.
- Saving settings with PatchCrab 0.2.0 or earlier, which doesn't know about pinning, removes your pins.
- There is no code signature, so Windows may show a warning. Compare the file with `SHA256SUMS.txt` before you run it.
- Without signing in with GitHub CLI, about 30 repositories can be checked per hour the first time, and about 60 when you check again within 24 hours.
- The English and Japanese translations haven't been reviewed by native speakers.

## [0.2.0] - 2026-12-29

0.2.0 정식 버전입니다. GitHub 주소로 새 프로그램을 설치하고, PatchCrab 자신도 업데이트할 수 있습니다.

- GitHub 주소로 저장소를 확인하고 새 프로그램을 설치합니다(`pcrab inspect`, `pcrab install`). 설치하기 전에 계획과 위험을 보여 주고, 설치하면 바로 목록에 등록합니다.
- 프로그램을 설치한 이유와 설치한 뒤 바꾼 설정을 기록합니다(`pcrab setup-log`).
- AI 에이전트가 따를 안내를 넣었습니다(`pcrab agent-guide`).
- PatchCrab이 스스로 업데이트합니다(`pcrab self-update`). 무설치 ZIP과 AppImage는 바꾸지 못하면 이전 파일로 되돌립니다. 저절로 업데이트하지는 않습니다.
- 정해진 간격으로 새 버전을 확인해 알립니다(`pcrab background`). 직접 켜기 전에는 꺼져 있습니다.
- 목록을 상태순, 이름순, 최근 설치 · 추가순으로 정렬합니다.
- 앱을 다시 켠 뒤에도 받던 파일을 이어받습니다.
- 설치에 실패하면 종료 코드와 설치 로그에서 이유를 찾아 알려 줍니다.
- 새 화면과 안내 문구는 한국어, 영어, 일본어로 표시합니다. 사용 안내(한국어, 영어)에 새 기능을 더했습니다.

0.2.0-rc.1 이후 바뀐 점

- Windows에서 백그라운드 확인 예약을 계정마다 따로 등록합니다. 다른 계정이 먼저 켠 PC에서도 켤 수 있고, 실패하면 어느 단계에서 왜 실패했는지 보여 줍니다.
- 백그라운드 확인을 끈 뒤 예약이 실제로 없어졌는지 확인하고, 남아 있거나 확인하지 못하면 알립니다.
- 자체 업데이트가 도중에 꺼져도 앱이 남습니다. 앱을 열거나 `pcrab self-update`를 실행하면 되돌리고, 알 수 없는 파일이 있으면 지우지 않습니다.
- 설정과 데이터 폴더가 PatchCrab과 다른 드라이브에 있어도 자체 업데이트를 합니다.
- 자체 업데이트에서 `나중에`를 고르면 받아 둔 설치 파일을 7일 동안 보관합니다.
- 자체 업데이트는 정식 버전만 받습니다.
- GitHub에서 설치한 뒤 새로 등록된 항목이 그 프로그램인지 확실하지 않으면 저장소를 연결하지 않고 확인을 요청합니다.
- 한 저장소에 패키지가 여럿이면 확인한 파일과 설치하는 파일이 항상 같습니다. 같은 저장소의 다른 패키지도 설치할 수 있습니다.
- `apt`를 실행하기 직전에 취소해도 설치하지 않습니다.
- 백그라운드에서 확인하는 동안 바꾼 설정을 잃지 않습니다.
- 공식 릴리스가 아닌 빌드는 화면과 `pcrab --version`에 `dev`와 커밋을 표시합니다.
- 시험판 `deb`는 이제 정식판보다 낮은 버전으로 등록됩니다.

시험판: Windows 11 ARM64, Linux(Ubuntu 24.04).

알려진 점

- `deb`로 설치한 0.2.0-rc.1은 0.2.0으로 스스로 업데이트하지 못합니다. 게시한 0.2.0-rc.1 `deb`는 위 변경 전에 만든 파일이라, Debian 패키지 규칙이 이 버전을 0.2.0보다 높게 보기 때문입니다. `sudo apt-get install --allow-downgrades ./PatchCrab_0.2.0_linux_<x64 또는 arm64>.deb`로 설치하세요.
- 0.1.0은 스스로 업데이트하지 못하므로, 0.2.0은 릴리스 페이지에서 받아 설치합니다.
- 코드 서명이 없어 Windows가 경고할 수 있습니다. 실행하기 전에 `SHA256SUMS.txt`와 비교하세요.
- GitHub CLI로 로그인하지 않으면 한 시간에 저장소 약 30개까지 확인할 수 있습니다.
- 영어와 일본어 번역은 원어민 검토를 받지 않았습니다.

The final 0.2.0 release. You can install new apps from a GitHub address, and PatchCrab can update itself.

- Checks a GitHub repository and installs its app (`pcrab inspect`, `pcrab install`). You see the plan and its risks first, and the app is added to your list right away.
- Keeps why an app was installed and what was set up afterwards (`pcrab setup-log`).
- Includes a guide for AI agents (`pcrab agent-guide`).
- PatchCrab can update itself (`pcrab self-update`). The portable ZIP and AppImage restore the previous files if replacing them fails. It never updates on its own.
- Can check for new versions on a schedule and notify you (`pcrab background`). Off until you turn it on.
- Sorts the list by status, by name, or by most recently installed or added.
- Resumes downloads after the app is restarted.
- Finds the reason for a failed install in its exit code and log.
- New screens and messages are available in English, Korean, and Japanese. The user guides (English and Korean) cover the new features.

Changes since 0.2.0-rc.1

- On Windows, each account now has its own background check schedule. You can turn it on even if another account did first, and if it fails, you see which step failed and why.
- After you turn off the background check, PatchCrab makes sure the schedule is gone and tells you if it isn't or can't be confirmed.
- The app survives an interrupted self-update. Opening the app or running `pcrab self-update` restores it, and files PatchCrab doesn't recognize are never deleted.
- Self-update works when PatchCrab and its data folder are on different drives.
- If you choose `Later` during a self-update, the downloaded installer is kept for 7 days.
- Self-update only offers stable versions.
- After installing from GitHub, PatchCrab asks you to check instead of linking the repository when it isn't sure the new entry is that app.
- When a repository has several packages, the file you reviewed is always the one that is installed. You can also install another package from the same repository.
- Canceling right before `apt` runs now stops the install.
- Settings you change during a background check are no longer lost.
- Builds that aren't official releases show `dev` and the commit in the app and in `pcrab --version`.
- Pre-release `deb` packages now rank below the final version.

Previews: Windows 11 ARM64 and Linux (Ubuntu 24.04).

Known issues

- A `deb` install of 0.2.0-rc.1 can't update itself to 0.2.0. The published 0.2.0-rc.1 `deb` was built before that change, so Debian package rules rank it above 0.2.0. Install it with `sudo apt-get install --allow-downgrades ./PatchCrab_0.2.0_linux_<x64 or arm64>.deb`.
- 0.1.0 can't update itself, so download 0.2.0 from the releases page.
- There is no code signature, so Windows may show a warning. Compare the file with `SHA256SUMS.txt` before you run it.
- Without signing in with GitHub CLI, about 30 repositories can be checked per hour.
- The English and Japanese translations haven't been reviewed by native speakers.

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
