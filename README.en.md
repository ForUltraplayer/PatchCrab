<p align="center">
  <img src="src-tauri/icons/icon.png" alt="PatchCrab" width="96" height="96">
</p>

<h1 align="center">PatchCrab</h1>

<p align="center">
  <strong>Track and update your Windows and Linux apps from one list — even the standalone downloads you lost track of.</strong>
</p>

<p align="center">
  <a href="https://github.com/ForUltraplayer/PatchCrab/releases/latest"><img src="https://img.shields.io/github/v/release/ForUltraplayer/PatchCrab?label=Release" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Windows-10%2F11%20x64-0078D4" alt="Windows 10/11 x64">
  <img src="https://img.shields.io/badge/ARM64-Windows%2011%20preview-lightgrey" alt="Windows 11 ARM64 preview">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%2024.04%20preview-lightgrey" alt="Linux (Ubuntu 24.04) preview">
  <img src="https://img.shields.io/badge/Built%20with-Tauri%20v2%20%C2%B7%20Rust-orange" alt="Tauri v2 · Rust">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue" alt="MIT License"></a>
</p>

<p align="center">
  <a href="README.md">한국어</a> · English<br>
  <a href="#how-it-keeps-you-in-control">How it works</a> ·
  <a href="#highlights">Highlights</a> ·
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#examples">Examples</a> ·
  <a href="#reference">Reference</a> ·
  <a href="#documentation">Docs</a>
</p>

---

Apps downloaded directly from GitHub, unzipped portable folders, and global npm or uv tools rarely share a single place to check for updates. PatchCrab gathers them into one list alongside your winget packages (or apt, flatpak, and snap on Linux), checks for new releases, and updates only what you select after showing you the plan.

Available in English, Korean, and Japanese, with the same capabilities in both the desktop app and the `pcrab` CLI.

![List of apps with available updates and the detail pane](docs/preview.en.png)

## How it keeps you in control

PatchCrab never modifies files or runs anything until you confirm.

- **Plan before execution**: Updates, fresh installs, and uninstalls all generate a reviewable plan first. Before anything runs, PatchCrab flags whether the current version will be uninstalled first, whether administrator rights are required, whether an app is running or services need to stop, and how the file can be verified. In the CLI, nothing executes until you pass `--plan <plan-id> --yes`.
- **Back up before replacing**: Portable apps are backed up before an update or version switch, and failed updates restore only the changed files. Global npm and uv tools can roll back by reinstalling the previous version. For installer, winget, and apt updates that can't be rolled back, PatchCrab tells you up front.
- **Repository ID verification & tag safety**: Installing from `Browse GitHub` never trusts the catalog URL blindly — PatchCrab verifies the repository ID directly with GitHub before proceeding. If a repository is deleted and recreated under the same name, PatchCrab warns you just like an ownership transfer. Tags passed in a URL, `--tag`, or `--to` cannot point to another repository or release.
- **No automatic updates or telemetry**: Scheduled checks are off by default, and closing the window stops everything. Turning on `Check for updates in the background` in Settings checks at your chosen interval (6–168 hours) and only notifies you, with no daemon left running. There is no PatchCrab server, no telemetry, and no upload of your app list. PatchCrab never reads browser download or browsing history and keeps your GitHub CLI (`gh`) token in memory only.
- **Hands-off boundaries**: Games, apps with anti-cheat, Windows components, drivers, and runtimes are never closed automatically. The `Security fix` label appears only when an available update resolves a confirmed vulnerability — its absence does not mean an app has no vulnerabilities.

For exact details on what is sent to each service and when, see [Security data and outbound values](docs/security-data.en.md).

## Highlights

- **Unified tracking with evidence-based linking**: Scans install records, winget, portable folders, npm, and uv (or apt, flatpak, and snap on Linux). Links a GitHub repository or winget package only when install records or download metadata match directly, showing similar names only as suggestions to confirm. Once you link a GitHub repository yourself, PatchCrab checks updates there and stops offering a winget package from a different publisher that happens to share the name.
- **`Browse GitHub` and `Install from link`**: Switch between `Installed` and `Browse GitHub` at the top of the window to find and install apps. `Browse GitHub` offers `Trending`, `New`, and `Popular` lists, refreshes only when you open the view, falls back to the bundled list offline, and links to author-provided translated READMEs when listed. `Install from link` works even when the catalog can't be fetched, and you can record why you installed an app along with any setup changes you make afterwards.
- **Smart asset matching & installer re-check**: Selects release assets matching your OS and CPU architecture (including `arm-64` and `x86-64`), prefers `.zip` when a release ships both `.exe` and `.zip` with the same name, and won't recommend ARM64 files on x64 PCs. If a `.exe` downloaded as a portable app turns out to be an installer, PatchCrab stops before running it, presents a new installer plan, and runs and registers the app only after you confirm.
- **Pick any release & pin versions**: Install or switch to a release other than the latest (`pcrab releases`, `pcrab install --tag`, `pcrab update --to`), with prereleases shown only when you opt in. Tags are matched literally, with a hint when only a leading `v` differs. Portable apps can switch to an older version after a backup (installer and `.deb` apps must be uninstalled first), and newer releases still show up as available updates afterwards. Use `Keep this version` (`pcrab pin`, undo with `--undo`) to pause updates on an app while still getting notified whenever a newer release carries a `Security fix`.
- **24-hour metadata cache & repo change tracking**: Reuses repository metadata for 24 hours to cut down GitHub API usage, while always re-checking live when creating an install or update plan. Tracks repository renames, ownership transfers, and delete-and-recreate swaps.
- **Full parity with the `pcrab` CLI & AI-agent workflow**: Everything in the desktop app works from the terminal too. Every command supports `--json` output and structured exit codes, and `pcrab agent-guide` prints a workflow guide for AI agents.

## Install

Download one package for your system from the [Releases page](https://github.com/ForUltraplayer/PatchCrab/releases/latest). The installer, portable ZIP, and `.deb` packages bundle both the desktop app and the `pcrab` CLI (the AppImage contains the desktop app only). Every release also includes `SHA256SUMS.txt` for verification.

| Platform | File | Notes |
|---|---|---|
| Windows 10/11 (x64) | `PatchCrab_<version>_windows_x64-setup.exe` | Most PCs; per-user install, no admin rights required |
| Windows 10/11 (x64, portable) | `PatchCrab_<version>_windows_x64_portable.zip` | Extract and run `patchcrab-desktop.exe` |
| Windows 11 (ARM64, preview) | `PatchCrab_<version>_windows_arm64-setup.exe`, `_portable.zip` | Installer or portable ZIP |
| Ubuntu 24.04+ (x64/ARM64, preview) | `PatchCrab_<version>_linux_<x64 or arm64>.deb` | `sudo apt install ./<file>` |
| Ubuntu 24.04+ (portable, preview) | `PatchCrab_<version>_linux_<x64 or arm64>.AppImage` | Make executable and run (app only) |

Windows ARM64 and Linux support are previews. See [what was checked in the previews](docs/guide.en.md#what-was-checked-in-the-previews) for current coverage.

- **CLI & WebView2**: The Windows installer offers to add `pcrab` to your PATH (the `.deb` installs `/usr/bin/pcrab`) and downloads WebView2 from Microsoft only if it is missing. Windows 11 and most Windows 10 PCs already include it.
- **Updating PatchCrab**: Starting with 0.2.0, use `Check for PatchCrab updates` in Settings or run `pcrab self-update`. If you are on 0.1.0, download the latest package manually from the Releases page.
- **Uninstalling**: Removing PatchCrab keeps your settings, history, and backups unless you explicitly choose to delete them.

Size, timing, and memory figures are medians of 5 runs on Windows 11 x64 (Ryzen 7 9800X3D, 234 installed apps).

| Metric | Result |
|---|---|
| Installer size | ~12 MB |
| Startup (until list is ready) | 0.6 s |
| Private memory while open (incl. WebView2) | ~116 MB (~430 MB summing shared memory per process) |
| First check (signed in to GitHub) | 21 s |
| Full recheck (signed in, 35 linked repos) | 9 s |

### If Windows shows a SmartScreen warning

PatchCrab is not code-signed yet, so Windows may show `Unknown publisher` and trigger a Microsoft Defender SmartScreen warning. Don't disable SmartScreen — verify the download before running it.

1. Download only from the [Releases page](https://github.com/ForUltraplayer/PatchCrab/releases/latest) above.
2. Compare your file's SHA-256 hash against `SHA256SUMS.txt` from the same release. If it doesn't match, delete the file.

   ```powershell
   # Windows (PowerShell)
   Get-FileHash .\PatchCrab_<version>_windows_x64-setup.exe
   ```

   ```bash
   # Linux
   sha256sum -c --ignore-missing SHA256SUMS.txt
   ```

3. Optional: if you have GitHub CLI (`gh`), verify the build provenance attestation from this repository's GitHub Actions workflow.

   ```powershell
   gh attestation verify .\PatchCrab_<version>_windows_x64-setup.exe --repo ForUltraplayer/PatchCrab
   ```

A match proves the file is identical to the release artifact published by GitHub Actions — it does not guarantee the software is bug-free.

## Quick start

### Desktop app

1. Launch PatchCrab and click `Check for updates`. The first scan builds the full app list, so it takes longer than subsequent checks.
2. Under `Update available`, select the apps you want to update and click `Review updates`.
3. Check the update method, release file, verification status, and rollback support, then confirm to run.
4. To find new apps, switch to `Browse GitHub` in the top bar or click `Install from link` and paste a repository URL.
5. For unlinked apps, open the detail pane to confirm a repository suggestion or winget ID. Drag and drop any portable app or folder into the window to register it manually.

If you track more than about 30 apps from GitHub, sign in with [GitHub CLI](https://cli.github.com) (`gh auth login`) first. Without signing in, GitHub's 60 requests/hour limit covers roughly 30 repositories on the first check and about 60 when rechecking within 24 hours.

### Terminal (`pcrab` CLI)

```powershell
pcrab check                                # check for new versions
pcrab list --outdated                      # list apps with updates
pcrab update <ID>                          # build an update plan without running it
pcrab update <ID> --plan <plan-id> --yes   # run the reviewed plan
```

## Examples

### Browse and install a new app from GitHub

```powershell
# Browse curated lists or search (does not use your GitHub API rate limit)
pcrab discover --feed popular --category media
pcrab discover --query clipboard --platform windows

# Inspect repo health, release asset, and verification (verifies repository ID)
pcrab inspect owner/repo --repo-id 123456789

# Create an install plan (runs nothing), then execute with the plan ID
pcrab install owner/repo --repo-id 123456789 --reason "Clipboard history manager"
pcrab install owner/repo --plan <plan-id> --yes
```

### Pick a specific release, downgrade a portable app, and pin versions

```powershell
# List releases for a repo or installed app (add --prerelease to include prereleases)
pcrab releases owner/repo
pcrab releases <ID> --prerelease

# Install a specific tag and pin it
pcrab install owner/repo --tag v1.4.0 --pin
pcrab install owner/repo --plan <plan-id> --yes

# Switch an installed portable app to an older release and pin it
pcrab update <ID> --to v1.4.0 --pin
pcrab update <ID> --plan <plan-id> --yes --allow-downgrade

# Pin the currently installed version, or unpin it later
pcrab pin <ID> --reason "2.0 breaks my plugin"
pcrab pin <ID> --undo
```

### Background update notifications and self-update

```powershell
# Notify on new versions every 24 hours (6–168 hours; off by default)
pcrab background on --interval-hours 24
pcrab background status
pcrab background off

# Update PatchCrab itself (0.2.0+)
pcrab self-update
pcrab self-update --plan <plan-id> --yes
```

### Refresh apt package lists on Linux (Ubuntu)

```bash
# Run sudo apt-get update (refreshes lists only; never updates packages)
pcrab refresh-index
pcrab check
pcrab list --source apt --outdated
```

## Reference

<details>
<summary><strong>CLI command reference</strong></summary>

Every command accepts the global flags `--json` (structured JSON output) and `--lang <ko|en|ja>` (one-off display language). See the [CLI reference](docs/cli.md) (Korean) for all options, exit codes, and JSON schemas, or the [command-line examples](docs/guide.en.md#command-line) in English.

| Group | Commands | What they do |
|---|---|---|
| Inspection & lists | `scan`, `check`, `refresh-index` (Linux), `list`, `show`, `history` | Scan installed apps, check updates and security advisories, filter lists, inspect details and history |
| Discovery & install | `discover`, `inspect`, `install`, `releases`, `setup-log` | Browse GitHub catalog, inspect repos pre-install, plan and run installs, list releases, log install reasons and setup steps |
| Updates & versions | `update`, `pin`, `skip`, `ignore`, `rollback`, `backups`, `uninstall` | Plan and run updates or version switches, pin/unpin, skip a version, ignore apps, roll back, manage backups, uninstall |
| Sources & organization | `suggest`, `link`, `unlink`, `register`, `unregister`, `dirs`, `protect`, `risk`, `note`, `origin-hide`, `received-show` | Search repo/winget matches, link/unlink manually, register portable apps and scan folders, prevent overwrites, set impact tiers and notes |
| App management | `self-update`, `background`, `diagnose`, `agent-guide` | Update PatchCrab itself, configure scheduled check notifications, build a diagnostics ZIP, print the AI-agent guide |

</details>

<details>
<summary><strong>Supported sources, matching, and rollback rules</strong></summary>

- **Windows sources**: HKLM (64-bit and 32-bit) and HKCU uninstall entries, winget packages, `%LOCALAPPDATA%\Programs` plus custom portable folders, global npm tools, and uv tools. Apps managed by both winget and GitHub merge into one row.
- **Linux sources (preview)**: User-installed apt, flatpak, and snap packages (excluding distribution defaults), portable AppImages, archives, and single binaries, `.deb` installs linked to GitHub, plus npm and uv tools.
- **Source linking**: Automatically links a GitHub repository only on exact evidence (install-record URL, publisher URL, NTFS `Zone.Identifier`, or archive metadata in `Downloads`). Similar names appear only as candidates. Manually linking a GitHub repository overrides a winget package from another publisher (`Use winget again` in details restores it).
- **Version resolution**: Portable executables without embedded version metadata are matched by SHA-256 against release assets of their linked repository. For self-updating apps with stale uninstall records, PatchCrab checks the executable version and product metadata before reporting `Up to date` or `Needs review`.
- **Rollback support**: Portable apps restore from backup; npm and uv tools reinstall the previous version; on Linux, flatpak reverts to the previous commit and snap reverts to the previous revision. Installer, winget, apt, and `.deb` updates cannot be rolled back.

</details>

<details>
<summary><strong>Known limitations (v0.3.0)</strong></summary>

- **Preview platforms**: Windows 11 ARM64 and Linux (Ubuntu 24.04 x64 and ARM64) are previews. See [what was checked in the previews](docs/guide.en.md#what-was-checked-in-the-previews).
- **Upgrading from 0.1.0**: PatchCrab 0.1.0 cannot update itself; download 0.3.0 directly from the Releases page.
- **Sharing settings with 0.2.0 or earlier**: Saving settings in PatchCrab 0.2.0 or earlier (which doesn't know about version pins) removes saved pins.
- **No code signature**: Windows may show a SmartScreen warning. Verify your download with `SHA256SUMS.txt` and `gh attestation verify` before running it.
- **GitHub API rate limit**: Without signing in via GitHub CLI, you can check roughly 30 repositories per hour on the first run, and about 60 when rechecking within 24 hours.
- **Downgrading**: Only portable apps can switch directly to an older version (after a backup). Apps installed via an installer or `.deb` must be uninstalled before installing an older release. Older versions may not be able to read settings or data saved by a newer version.
- **`Browse GitHub` catalog**: Built from public data in [patchcrab-catalog](https://github.com/ForUltraplayer/patchcrab-catalog). Being listed does not mean the release binaries were audited — always review the verification info and cautions before installing.
- **Translations**: The English and Japanese translations have not been reviewed by native speakers yet.

See the [User guide](docs/guide.en.md#limits) and [Security data and outbound values](docs/security-data.en.md#limits-and-cautions) for additional limits.

</details>

<details>
<summary><strong>FAQ</strong></summary>

- **What about macOS?**
  No money, so no Mac. No Mac, so no macOS build yet. If you have a Mac and would like to help test, please open an issue.
- **It says the GitHub rate limit was reached.**
  Unauthenticated GitHub requests are capped at 60 per hour — enough for about 30 repositories on the first check. Because repository metadata is reused for 24 hours, checking again within that window covers roughly 60. Any remaining apps are checked first once the limit resets. Install [GitHub CLI](https://cli.github.com) and run `gh auth login` to raise the limit to 5,000 requests per hour.
- **Does it work without winget?**
  Yes, though new versions of winget-managed apps won't be checked. winget ships with App Installer from Microsoft Store.
- **A listed app never shows a new version.**
  PatchCrab won't guess where an app came from. Open its details to link a GitHub repository or confirm a winget ID.
- **An update failed.**
  If it looks like a PatchCrab bug, click `Copy problem details` on the failed result and paste it into a [bug report](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=bug.yml). You can also attach a diagnostics ZIP from `Save diagnostics` — it is saved locally and never uploaded automatically.

</details>

<details>
<summary><strong>Similar tools</strong></summary>

Compiled from each project's official docs and source code on 2026-12-26 (not tested live). "None" means no support was found in that documentation or source.

| Tool (version checked) | Better choice for | Difference from PatchCrab |
|---|---|---|
| [Komi Store](https://github.com/komi-store/komi-store) 1.9.4 (formerly GitHub Store) | Browsing and installing new apps from GitHub, Codeberg, or Forgejo<br>Android or macOS | Tracks installed apps on Android only<br>Desktop hands installers to the OS without keeping a record<br>No winget/npm integration or CLI |
| [UniGetUI](https://github.com/Devolutions/UniGetUI) 2027.1.0 | Installing apps from winget, Scoop, Chocolatey, and more<br>Scheduled automatic updates, migrating lists to a new PC | No GitHub source linking for portable apps outside package managers |
| [winget](https://github.com/microsoft/winget-cli) 1.30.320 | Installing and updating winget packages in one command<br>Declarative machine setup, enterprise policy management | Updates winget packages only (PatchCrab also delegates winget updates to winget) |
| [Topgrade](https://github.com/topgrade-rs/topgrade) 18.0.0 | Updating OS, firmware, and dev tools in one command<br>macOS or BSD | Runs each package manager's own upgrade command in sequence<br>No per-app list or source linking |

</details>

<details>
<summary><strong>Building from source</strong></summary>

Requires Rust 1.97+ (edition 2024), Node.js 20+ (22.18+ for `npm test` and `npm run check:screens`), and the WebView2 Runtime on Windows.

```powershell
# Windows: install dependencies, build frontend, build workspace
npm install --no-audit --no-fund
npm run build
cargo build --workspace

# Package release artifacts for the current machine (outputs to release/)
npm run package
```

On Linux (Ubuntu 24.04), install the system build packages first:

```bash
sudo apt install build-essential curl file libssl-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf xdg-utils
npm install --no-audit --no-fund
npm run build
npm run package
```

See [Contributing](CONTRIBUTING.en.md#building-from-source) for ARM64 builds, automated tests, layout checks, and translation checks.

</details>

## Documentation

| Document | Contents |
|---|---|
| [User guide](docs/guide.en.md) | App workflows, full feature list, CLI examples, file locations, preview coverage, limits |
| [CLI reference](docs/cli.md) (Korean) | All commands and options, exit codes, JSON schemas, AI-agent workflow |
| [Security data and outbound values](docs/security-data.en.md) | Data sources, outbound requests, local logs and diagnostics files |
| [Design](docs/design.md) (Korean) | Architecture, alternatives evaluated, decision rules |
| [Glossary](docs/glossary.md) (Korean) | Terminology across Korean, English, and Japanese |
| [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.en.md) · [Security policy](SECURITY.md) | Release notes · bug reports, translations, building from source · private vulnerability reporting |

## License

PatchCrab is licensed under the [MIT License](LICENSE). The bundled Pretendard font subset is licensed under SIL OFL 1.1 ([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt)). Third-party library notices are included in `licenses\THIRD-PARTY.txt` inside the install folder.
