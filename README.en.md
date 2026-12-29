<p align="center">
  <img src="src-tauri/icons/icon.png" alt="PatchCrab" width="96" height="96">
</p>

<h1 align="center">PatchCrab</h1>

<p align="center">
  <strong>Keep every installed app up to date on Windows and Linux from one list, even the ones you forgot where you got.</strong>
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

GitHub downloads, unzipped portable apps, and npm or uv tools have no single place that announces new versions. PatchCrab lists them with your winget apps and updates only the ones you pick.

- **Finds where an app came from.** Install records and download marks link it to a GitHub repository or winget package. Look-alike names stay candidates.
- **Warns before it runs anything.** It flags updates that remove the current version first, need administrator rights, involve a running app or a service that must stop, or use a file it can't verify.
- **Rolls back where it can.** Portable apps from a backup, npm and uv tools by reinstalling the previous version. Installer and winget updates can't be rolled back, and you're told before you start.
- **Installs from a GitHub link.** Paste a repository address, check the file for this PC, how it is verified, and its risks, then install. Your reason is kept with the app. You can also look through apps in `Browse GitHub` and install them after the same checks.
- **Lets you choose the version.** Pick a release other than the latest, or pin the one you have. Security fixes are still pointed out while an app is pinned.
- **Same jobs in the app and the CLI.** `pcrab` has JSON output and a plan-then-confirm flow, so AI agents can use it.

PatchCrab is available in English, Korean, and Japanese. On Linux (Ubuntu-focused, preview), it lists apt, flatpak, and snap packages instead of winget.

![The list of apps with updates and the details of one app](docs/preview.en.png)

## Install

Download one file for your PC from the [releases page](https://github.com/ForUltraplayer/PatchCrab/releases/latest). It contains the app and the CLI (the AppImage has only the app).

| PC | File | Notes |
|---|---|---|
| Windows 10/11 (x64) | `PatchCrab_<version>_windows_x64-setup.exe` | Most PCs; current-user install, no admin rights |
| Windows 10/11 (x64, portable) | `PatchCrab_<version>_windows_x64_portable.zip` | Extract and run `patchcrab-desktop.exe` |
| Windows 11 (ARM64, preview) | `PatchCrab_<version>_windows_arm64-setup.exe` · `_portable.zip` | Installer or portable ZIP |
| Ubuntu 24.04+ (x64/ARM64, preview) | `PatchCrab_<version>_linux_<x64 or arm64>.deb` | `sudo apt install ./<file>` |
| Ubuntu 24.04+ (portable, preview) | `PatchCrab_<version>_linux_<x64 or arm64>.AppImage` | Make executable and run |

ARM64 and Linux are previews. See [what has and hasn't been checked](docs/guide.en.md#what-was-checked-in-the-previews).

- **CLI & WebView2**: The Windows installer offers to add `pcrab` to PATH (the `.deb` installs `/usr/bin/pcrab`) and downloads WebView2 only if it's missing (Windows 11 and most Windows 10 PCs have it).
- **Updating**: From 0.2.0, use `Check for PatchCrab updates` in Settings or run `pcrab self-update`. On 0.1.0, get the new file from the releases page.
- **Uninstalling**: Uninstalling keeps settings, history, and backups unless you choose to delete them.

Timings and memory are medians of 5 runs on Windows 11 x64 (Ryzen 7 9800X3D, 234 apps).

| Metric | Result |
|---|---|
| Installer size | ~11 MB |
| Startup, until the list is ready | 0.6 s |
| Private memory while open, incl. WebView2 | ~116 MB (~430 MB if shared memory is summed per process) |
| First check, GitHub signed in | 21 s |
| Full recheck, GitHub signed in, 35 linked repos | 9 s |

### If Windows shows a warning

PatchCrab isn't code-signed yet, so Windows shows `Unknown publisher` and SmartScreen may warn. Don't turn the warning off; verify the file before running it.

1. Download only from the releases page above.
2. Compare the file's SHA-256 with `SHA256SUMS.txt` in the same release. If they differ, delete the file.

   ```powershell
   Get-FileHash .\PatchCrab_<version>_windows_x64-setup.exe
   ```

3. Optional: with GitHub CLI (`gh`), check that GitHub Actions in this repository built the file.

   ```powershell
   gh attestation verify .\PatchCrab_<version>_windows_x64-setup.exe --repo ForUltraplayer/PatchCrab
   ```

A match means the file is exactly the one published. It doesn't guarantee the program has no problems.

## First steps

1. Open PatchCrab and click `Check for updates`. The first check builds the full list, so it takes longer than later checks.
2. Under `Update available`, check the apps to update and click `Review updates`.
3. Review the method, file, verification, and rollback support, then run it.
4. For an app that isn't linked, find repository candidates or a winget ID in its details and confirm one. Drag in any portable app that wasn't found.

With more than about 30 apps from GitHub, sign in with GitHub CLI first ([why](#it-says-the-github-rate-limit-was-reached)).

In a terminal:

```powershell
pcrab check                      # look for new versions
pcrab list --outdated            # apps with an update
pcrab update <ID>                # shows a plan, runs nothing
pcrab update <ID> --plan <plan ID> --yes
pcrab install <owner/repo>        # shows an install plan, runs nothing
pcrab discover --feed popular    # browse GitHub apps
```

All commands and the steps for AI agents are in the [CLI documentation](docs/cli.md) (Korean). The [user guide](docs/guide.en.md#command-line) has more examples in English.

## What it doesn't do

- **No automatic updates.** Nothing is scheduled by default, and closing the window ends everything. Turn on `Check for updates in the background` in Settings to check every 6 to 168 hours. It only notifies you, and no process stays running.
- **No telemetry or full app-list uploads.** There is no PatchCrab server. Each service gets only what its lookup needs, such as a repository or package name.
- **Not antivirus software.** `Security fix` appears only when an available update resolves a confirmed vulnerability. No label doesn't mean no vulnerabilities.
- **Leaves games alone.** Games, apps with anti-cheat, and Windows components are never closed.

PatchCrab never reads your browser's download or browsing history, and keeps the `gh` token in memory only. For what is sent to each service and when, see [security data and outbound values](docs/security-data.en.md).

## FAQ

### What about macOS?

No money, so no Mac. No Mac, so no macOS version. If you have one and would like to help test, please open an issue.

### It says the GitHub rate limit was reached

Without signing in, GitHub allows 60 requests an hour, enough for about 30 repositories the first time. Repository details aren't requested again for 24 hours, so checking again within that time covers about 60. When you check again after the limit resets, the rest go first. Install [GitHub CLI](https://cli.github.com) and run `gh auth login` to get 5,000 requests an hour.

### Does it work without winget?

Yes, except that new versions of apps listed in winget can't be checked. winget comes with App Installer from Microsoft Store.

### A listed app never shows a new version

PatchCrab doesn't guess where an app came from. Link a repository or confirm a winget ID in its details.

### An update failed

If it looks like a PatchCrab bug, click `Copy problem details` and paste it into a [bug report](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=bug.yml). You can also attach a diagnostics ZIP from `Save diagnostics`; it is saved on your PC only and never sent automatically.

## Similar tools

Based on each tool's official docs and source code on 2026-12-26; we didn't install them. "No" means we found none there.

| Tool (version checked) | Better choice for | Difference from PatchCrab |
|---|---|---|
| [Komi Store](https://github.com/komi-store/komi-store) 1.9.4 (formerly GitHub Store) | Browsing and installing new apps from GitHub, Codeberg, or Forgejo<br>Android or macOS | Tracks installed apps only on Android<br>Desktop hands installers to the OS, keeps no record<br>No winget/npm support or CLI |
| [UniGetUI](https://github.com/Devolutions/UniGetUI) 2027.1.0 | New apps from winget, Scoop, Chocolatey, and more<br>Scheduled updates, moving your list to a new PC | No GitHub linking for portable apps outside package managers |
| [winget](https://github.com/microsoft/winget-cli) 1.30.320 | One command for winget packages<br>PC setup from a file, company policies | Updates only winget packages (PatchCrab updates those through winget too) |
| [Topgrade](https://github.com/topgrade-rs/topgrade) 18.0.0 | One command for the OS, firmware, and developer tools<br>macOS or BSD | Runs each package manager's update command<br>No per-app list or source linking |

## More documentation

| Document | Contents |
|---|---|
| [User guide](docs/guide.en.md) | Tasks in the app, features, command examples, file locations, preview coverage, limits |
| [CLI](docs/cli.md) (Korean) | Commands and options, exit codes, JSON format, steps for AI agents |
| [Security data and outbound values](docs/security-data.en.md) | Data sources, what is sent, logs and diagnostics files |
| [Design](docs/design.md) (Korean) | Stack and alternatives, feature decision rules |
| [Glossary](docs/glossary.md) (Korean) | Terms in Korean, English, and Japanese |
| [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.en.md) · [Security policy](SECURITY.md) | Changes by version · reports, translations, building from source · how to report a vulnerability |

## License

MIT License ([LICENSE](LICENSE)). The bundled Pretendard font subset is licensed under SIL OFL 1.1 ([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt)). Notices for third-party libraries are in `licenses\THIRD-PARTY.txt` in the install folder.
