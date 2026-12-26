<p align="center">
  <img src="src-tauri/icons/icon.png" alt="PatchCrab" width="96" height="96">
</p>

<h1 align="center">PatchCrab</h1>

<p align="center">
  <strong>Keep every installed app up to date from one list, even the ones you forgot where you got. For Windows and Linux.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4" alt="Windows 10/11 x64">
  <img src="https://img.shields.io/badge/ARM64-Windows%2011%20preview-lightgrey" alt="Windows 11 ARM64 preview">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%2024.04%20preview-lightgrey" alt="Linux (Ubuntu 24.04) preview">
  <img src="https://img.shields.io/badge/Built%20with-Tauri%20v2%20%C2%B7%20Rust-orange" alt="Tauri v2 · Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue" alt="MIT License"></a>
</p>

<p align="center">
  <a href="README.md">한국어</a> · English<br>
  <a href="#install">Install</a> ·
  <a href="#first-steps">First steps</a> ·
  <a href="#what-it-doesnt-do">What it doesn't do</a> ·
  <a href="#faq">FAQ</a> ·
  <a href="#similar-tools">Similar tools</a> ·
  <a href="#more-documentation">More documentation</a>
</p>

---

Apps you downloaded from GitHub, portable apps you only unzipped, and tools installed with npm or uv have no common place that tells you about new versions. PatchCrab puts them in one list together with your winget apps, checks for new versions, and updates only the ones you pick.

- **It finds where an app came from.** PatchCrab compares install records and download marks on files to link an app to its GitHub repository or winget package. If only the name is similar, it shows a candidate and doesn't link it.
- **It warns you before it runs anything.** You see in advance which updates remove the current version first, need administrator rights, involve a running app or a service that has to stop, or use a file that can't be verified.
- **You can roll back.** Portable apps are restored from a backup, and npm and uv tools by reinstalling the previous version. Apps updated with an installer or winget can't be rolled back, and PatchCrab says so before you start.
- **The app and the command line do the same things.** The CLI (`pcrab`, shorter to type than the product name) has JSON output and a plan-then-confirm flow, so AI agents can use it too.

PatchCrab is available in English, Korean, and Japanese. On Linux (Ubuntu-focused, preview), it lists apt, flatpak, and snap packages instead of winget.

![The list of apps with updates and the details of one app](docs/preview.en.png)

## Install

Download one file for your PC from the [releases page](https://github.com/ForUltraplayer/PatchCrab/releases/latest). It contains both the app and the CLI (the AppImage has only the app).

| PC | File | Notes |
|---|---|---|
| Windows 10 and 11 (x64) | `PatchCrab_<version>_windows_x64-setup.exe` | For most PCs. Installs for the current user, no administrator rights needed |
| Windows 10 and 11 (x64), without installing | `PatchCrab_<version>_windows_x64_portable.zip` | Extract it and run `patchcrab-desktop.exe` |
| Windows 11 (ARM64, preview) | `PatchCrab_<version>_windows_arm64-setup.exe` · `_portable.zip` | Use this instead of the x64 file on an ARM64 PC |
| Ubuntu 24.04 or later (x64 and ARM64, preview) | `PatchCrab_<version>_linux_<x64 or arm64>.deb` | `sudo apt install ./<file>` |
| Ubuntu 24.04 or later, without installing | `PatchCrab_<version>_linux_<x64 or arm64>.AppImage` | Make it executable, then run it |

- **WebView2**: On Windows, PatchCrab uses the Microsoft Edge WebView2 Runtime to show its window. Windows 11 and most Windows 10 PCs already have it. If it's missing, the installer downloads it from Microsoft, which is the only time installing needs the internet. The portable ZIP doesn't install it but shows where to get it.
- **Command line**: After copying the files, the installer asks whether to add the `pcrab` command to your PATH. If you leave it off, PATH isn't changed. The `deb` installs `/usr/bin/pcrab`.
- **New versions**: PatchCrab appears in its own list but doesn't replace itself. Download the new installer from the releases page and run it. Your settings and history are kept.
- **Uninstall**: Use Windows `Settings` → `Apps`. Your settings, history, and backups are kept unless you select the option in the uninstaller and confirm once more.

The installer is about 11 MB. These are medians of five runs on the development PC (Windows 11 x64, Ryzen 7 9800X3D) with 234 apps in the list: 0.6 seconds from starting the app until the list is ready, about 116 MB of private memory while it's open, including WebView2 (about 430 MB if shared memory is added up for each process). Signed in to GitHub, the first check took 21 seconds and checking everything again, including 35 linked repositories, took 9 seconds. Your PC and connection will differ.

ARM64 and Linux are previews. The [user guide](docs/guide.en.md#what-was-checked-in-the-previews) lists what has and hasn't been checked.

### If Windows shows a warning

PatchCrab doesn't have a code signing certificate yet. Windows shows it as an `Unknown publisher`, and Microsoft Defender SmartScreen may warn about it because it's a new file that few people have downloaded. Don't turn the warning off. Before you run the file, check that it's the same one that was published.

1. Download only from the releases page above.
2. Calculate the SHA-256 of the file in PowerShell.

   ```powershell
   Get-FileHash .\PatchCrab_0.1.0_windows_x64-setup.exe
   ```

3. Compare it with the value in `SHA256SUMS.txt` in the same release. If they differ, delete the file and don't run it.
4. With GitHub CLI (`gh`), you can also check that the file was built by GitHub Actions in this repository.

   ```powershell
   gh attestation verify .\PatchCrab_0.1.0_windows_x64-setup.exe --repo ForUltraplayer/PatchCrab
   ```

A match means the file is exactly the one that was published. It doesn't guarantee that the program has no problems.

## First steps

1. Open PatchCrab and click `Check for updates`. The first check builds the list and looks up new versions, which can take about a minute.
2. Under `Update available`, check the apps you want to update and click `Review updates`.
3. Review the method, the file, how it's verified, and whether you can roll back, then run it. Apps that need your attention come first, with the reason.
4. For an app that isn't linked, look for repository candidates or a winget ID in its details and confirm one yourself. If a portable app wasn't found, drag it into the window.

If you have more than about 30 apps from GitHub, sign in with GitHub CLI first. The reason is [below](#it-says-the-github-rate-limit-was-reached).

In a terminal, it looks like this. All commands and the steps for AI agents are in the [CLI documentation](docs/cli.md) (Korean); the [user guide](docs/guide.en.md#command-line) has more examples in English.

```powershell
pcrab check                      # look for new versions
pcrab list --outdated            # apps with an update
pcrab update <ID>                # shows a plan, runs nothing
pcrab update <ID> --plan <plan ID> --yes
```

## What it doesn't do

- **It doesn't update by itself.** There are no scheduled runs or background services, and closing the window ends everything. Only the updates you pick and confirm are run.
- **It doesn't send your full list of installed apps anywhere.** Looking up a new version or a vulnerability sends each service only what it needs, such as the name of that repository or package. There is no server of ours and no usage statistics.
- **It isn't antivirus software.** `Security fix` appears only when an available update resolves a confirmed vulnerability. No label doesn't mean no vulnerabilities.
- **It leaves games alone.** Games, apps with anti-cheat, and Windows components are never closed. Look for new versions of a game where you got it.
- **It doesn't find and install new apps.** It works with what is already installed.

<details>
<summary><strong>Everything that is sent</strong></summary>

| Target | Values sent | When |
|---|---|---|
| npm registry (`registry.npmjs.org`) · PyPI (`pypi.org`) | Name and installed version of tools installed from that registry (one request per tool) | `check` · `Check for updates` |
| GitHub releases (`api.github.com`) | Linked repository name (`owner/repo`)<br>For apps whose install record has only the GitHub address of the maker: repository names built from the maker name and the app name | `check` · `Check for updates` |
| winget (the `winget` command connects by itself) | Whatever `winget` sends when it downloads its package list and looks up packages | `scan` · `check` · `Check for updates` |
| GitHub release files · winget · npm · PyPI | Download requests for the files to update | After you confirm and run an update |
| GitHub advisories (`api.github.com`) | Linked repository name (`owner/repo`) | `check` · `Check for updates` |
| CISA KEV (`www.cisa.gov`) | None (full list downloaded and matched locally) | `check` · `Check for updates` |
| NVD (`services.nvd.nist.gov`) | CVE IDs only (max 5 per check) | `check` · `Check for updates` |
| winget package repository (`raw.githubusercontent.com`) | ID and new version number of winget packages that have an update | `check` · `Check for updates` |
| GitHub Search API (`api.github.com`) | App name being searched | User click · `suggest` |
| Linux: flatpak remotes · snap store | Whatever `flatpak` and `snapd` send when they ask for new versions | `check` · `Check for updates` |
| Linux: apt repositories | Whatever `apt-get update` sends | `refresh-index` · clicking `Refresh package lists` |

- **Never reads browser download history or browsing history.**
- The installed-app list is never sent in one request. Computer name, user name, and install paths are never sent.
- Names of tools confirmed to come from another registry, git, a local folder, or a file URL are not sent to npm or PyPI.
- GitHub tokens come from `gh auth token` in memory only and are never saved to disk or logs.
- Logs and diagnostics files stay on your PC and are never sent automatically. See [docs/security-data.md](docs/security-data.md#로컬-로그와-진단-파일) (Korean) for what goes in, what is hidden, and how to delete them.
- Release notes and external descriptions render as plain text without executing HTML, scripts, or links; only `https://` links open in the default browser.
- See [docs/security-data.md](docs/security-data.md) (Korean) for the full source table, caching, and rate-limit details.

</details>

## FAQ

**What about macOS?** No money, so no Mac. No Mac, so no macOS version. If you have one and would like to help test, please open an issue.

#### It says the GitHub rate limit was reached

GitHub accepts only 60 requests an hour from a PC that isn't signed in. Checking one repository usually takes two requests, so about 30 can be checked at a time. The remaining apps are checked first the next time, after the limit resets.

Install [GitHub CLI](https://cli.github.com) and run `gh auth login` in a terminal to raise the limit to 5,000 requests an hour. PatchCrab gets the token from `gh`, keeps it in memory only, and never saves it.

#### Does it work without winget?

Apps from GitHub, portable apps, and npm and uv tools are still checked. Only new versions of apps listed in winget can't be. winget comes with App Installer from Microsoft Store.

#### An app is in the list, but PatchCrab never shows a new version for it

PatchCrab doesn't guess when it isn't sure where an app came from. Link the repository or find and confirm the winget ID in the details, and it's checked from then on.

#### An update failed

The results show the reason and what to do next. If it looks like a problem in PatchCrab, click `Copy problem details` and paste it into a [bug report](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=bug.yml). A diagnostics file is created only on your PC and never sent automatically.

## Similar tools

Checked on 2026-12-26 in each tool's official documentation and source code. We didn't install them to compare.

| Tool (version checked) | Better choice when | How it differs from PatchCrab |
|---|---|---|
| [Komi Store](https://github.com/komi-store/komi-store) 1.9.4 (formerly GitHub Store) | You want to discover and install new apps from GitHub, Codeberg, or Forgejo, or you use Android or macOS | Finding installed apps, linking them to repositories, and tracking new versions are only in the Android version. The desktop version hands the downloaded installer to the operating system and keeps no record of it. We found no winget or npm support and no CLI |
| [UniGetUI](https://github.com/Devolutions/UniGetUI) 2027.1.0 | You want to find and install new apps from many package managers such as winget, Scoop, and Chocolatey, or need scheduled automatic updates or moving your list to a new PC | We found no way to link portable apps outside a package manager to their GitHub repositories |
| [winget](https://github.com/microsoft/winget-cli) 1.30.320 | You want one command to install and update winget packages, set up a PC from a file, or manage PCs with company policies | Updates only packages listed in winget. PatchCrab also updates those through winget |
| [Topgrade](https://github.com/topgrade-rs/topgrade) 18.0.0 | You want one command to update everything, including the operating system, firmware, and developer tools, or you use macOS or BSD | Runs the update command of each package manager in turn. We found no per-app list or linking to a source |

PatchCrab fits when you have many installed apps whose source you forgot or that no package manager covers, and when you want to review each update.

## More documentation

| Document | Contents |
|---|---|
| [User guide](docs/guide.en.md) | What you can do in the app, all features, command examples, where files are kept, what was checked in the previews, limits |
| [CLI](docs/cli.md) (Korean) | Commands and options, exit codes, JSON format, steps for AI agents |
| [Security data and outbound values](docs/security-data.md) (Korean) | Data sources, what is sent, logs and diagnostics files |
| [Design](docs/design.md) (Korean) | Stack and alternatives, how each feature decides |
| [Glossary](docs/glossary.md) (Korean) | Terms in Korean, English, and Japanese |
| [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.en.md) · [Security policy](SECURITY.md) | Changes by version · reports, translations, building from source · how to report a vulnerability |

## License

MIT License ([LICENSE](LICENSE)). The bundled Pretendard font subset is licensed under SIL OFL 1.1 ([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt)). Notices for the third-party libraries are in `licenses\THIRD-PARTY.txt` in the install folder.
