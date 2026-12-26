<p align="center">
  <img src="src-tauri/icons/icon.png" alt="AppKeep" width="96" height="96">
</p>

<h1 align="center">AppKeep</h1>

<p align="center">
  <strong>A Windows and Linux update tracker that lists installed apps and new releases from GitHub, portable folders, winget, npm, and uv in one place</strong>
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
  <a href="#highlights">Highlights</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#reference">Reference</a> ·
  <a href="#building-from-source">Build</a> ·
  <a href="#license">License</a>
</p>

---

AppKeep is a Windows desktop app and CLI (`appkeep`) that brings installed software and new versions from GitHub releases, portable folders, winget packages, and global npm/uv tools into one unified list. On Linux (Ubuntu-focused, preview), it lists apt, flatpak, and snap packages instead of winget.

As an optional indicator, it marks a row with `Security fix` only when an available update resolves a confirmed vulnerability in the installed version. It is not a security suite or antivirus and does not aim to audit every vulnerability.

![AppKeep Preview](docs/preview.en.png)

> [!NOTE]
> **User-selected updates only**: AppKeep updates only the items you explicitly select and confirm. It has no auto-update, scheduled tasks, or background daemon.

## Highlights

- **Unified multi-source detection**: Scans HKLM 64/32-bit and HKCU uninstall entries, winget packages, `%LOCALAPPDATA%\Programs` plus user-added portable folders, global npm packages, and uv tools. Entries managed by both winget and GitHub are merged into a single row.
- **Evidence-based linking & rename tracking**: Links a GitHub repository only on exact evidence (registry URL, resolved owner URL, NTFS `Zone.Identifier`, or `Downloads` archive stream). Name-similar repositories are shown only as user-confirmed candidates. Tracks GitHub 301/302 transfers and renames.
- **Confirmed winget IDs**: When winget lists an app under another name and doesn't recognize it, AppKeep finds packages with the same name, compares them with the installed app, and checks for updates only with the ID you confirm.
- **Version detection by file hash**: A portable file without version information gets its version from the linked repository when its SHA-256 matches a release file. The match is shown as evidence.
- **Outdated install records**: Apps that update themselves can leave an old version in the install record. If the version of the .exe file is at or above the latest version and clearly belongs to the same product, the app is shown as `Up to date`; if that is uncertain, it is shown as `Needs review`.
- **Verified selective updates & portable rollback**: Pins `winget` upgrades to the planned `--version`, launches GitHub installers visibly with `Zone.Identifier` preserved, and protects portable updates with SHA-256 verification, Authenticode signer checks, user-config preservation (`new-defaults`), backups, and subset-only rollback on failure.
- **Confirm updates that could remove an app**: Some winget updates uninstall the current version before installing the new one. AppKeep points these out and runs them only after you confirm separately. If an update fails, AppKeep checks whether the app is still installed and, if it's gone, shows how to reinstall it. Failure reasons follow the official documentation.
- **Close running apps and stop midway**: AppKeep asks a running app to close only when you click the button, and waits for your answer if the app asks about unsaved work. Force closing needs one more confirmation. While updating several apps, choose `Stop after this one` and continue with the rest later.
- **Keeps the install scope**: Shows whether an app is installed for all users or only for you, and stops updates that would switch the scope or install a second copy. If an update needs administrator rights, or can't run with them, AppKeep tells you before it starts. You can review just the items that need administrator rights and continue with them.
- **Checks services and drivers**: Shows which services have to stop for an update, stops them only after you confirm, and starts them again even if the update fails. Updates that replace a driver need a separate confirmation, and AppKeep tells you whether to restart afterwards.
- **Downloads that finish on slow connections**: There is no overall time limit while data keeps arriving, and interrupted downloads resume. AppKeep shows the download size and any lack of disk space before you start, and can retry only the failed items.
- **Local logs and diagnostics file**: Keeps step-by-step logs of updates and uninstalls on your PC only (up to 5 MB) and creates a diagnostics file you can attach to a report. User name, PC name, and secrets are hidden, and nothing is sent automatically. If AppKeep closed in the middle of an update, it checks the result and tells you the next time it opens.
- **Update impact filter & `Unknown source` view**: Shows each app as `Low impact`, `Medium impact`, `High impact`, or `Unknown impact` (you can change it), and lets you filter by impact and use `Select all`. Updates that uninstall the current version first count as `High impact`. `High impact` is left out of `Select all` unless `High` is the only filter you turned on. Includes an `Unknown source` view sorted with unsigned binaries first, searchable single-line notes (up to 200 chars), and drag-and-drop `Add app`.
- **Downloaded files kept apart**: Installers and older executables left in the Downloads folder are folded into `Downloaded files`, so they aren't mistaken for installed apps. AppKeep never moves or deletes them.
- **npm & uv tool updates**: Shows installed version, latest version, and publish date for global tools in the same list and updates them together with other apps. It installs the exact version shown and can roll back by reinstalling the previous one. Only tools installed from the public npm registry or PyPI are updated.
- **apt, flatpak, and snap on Linux (preview)**: Lists only the packages you installed yourself, not the ones that came with the distribution. If packages you didn't select would change or be removed, AppKeep shows them first and asks for a separate confirmation. It asks for administrator rights only for the one command that needs them. AppImages, archives, single executables, and `.deb` files from GitHub are updated too.
- **Uninstall**: Runs the registered uninstaller, Windows Installer, or winget, or moves a portable app to the Recycle Bin. You review one app at a time, and AppKeep then checks whether it is really gone.
- **Confirmed security-fix indicator (secondary feature)**: Labels `Security fix` only when an available update resolves a confirmed vulnerability and floats those entries to the top of `Update available`. The detail pane shows the reason and collapsible `Evidence` (IDs, severity, vulnerable range, fixed version, source, check time, link).
- **Offline-first UI & agent-friendly CLI**: Renders with locally bundled assets (Pretendard subset woff2 and `lucide-react`) with no CDN or webfont requests. The shared-core `appkeep` CLI supports `--json` (`schema_version: "2.0"`), `--dry-run`, and structured exit codes.
- **Korean, English, and Japanese support**: Both the desktop app and CLI support Korean, English, and Japanese. They follow your Windows display language by default (falling back to English for other languages), and you can switch in `Settings` → `Language` or with CLI `--lang`. Repository descriptions, release notes, security advisory titles, and winget output stay in their original text.

## Installation

No prebuilt release binaries are published yet. Follow [Building from Source](#building-from-source) to compile `appkeep-desktop.exe` and `appkeep.exe`.

| Item | Details |
|---|---|
| OS | Windows 10/11 (x64)<br>Windows 11 (ARM64, preview)<br>Linux (x64 and ARM64, Ubuntu 24.04 or later, preview) |
| Runtime | Windows: WebView2 Runtime<br>Linux: WebKitGTK 4.1 (installed with the `deb`, bundled in the AppImage) |
| Config path | Windows: `%APPDATA%\AppKeep\config.json`<br>Linux: `~/.config/appkeep/config.json` |
| Data path | Windows: `%LOCALAPPDATA%\AppKeep`<br>Linux: `~/.local/share/appkeep` and `~/.cache/appkeep`<br>(overridable via `APPKEEP_DATA_DIR`) |
| Log path | Windows: `%LOCALAPPDATA%\AppKeep\logs`<br>Linux: `~/.local/share/appkeep/logs`<br>(safe to delete once the app is closed) |

> [!NOTE]
> **Windows ARM64 support is a preview.** The build, automated tests, CLI, and app window were checked on a Windows 11 ARM64 virtual machine in GitHub Actions. Nobody has used it on a real ARM64 PC yet, and no app update or uninstall has been run to completion there. See [docs/design.md](docs/design.md#지원-플랫폼) (Korean) for what was checked.

> [!NOTE]
> **Linux support is a preview.** Updates and uninstalls of apt, flatpak, snap, AppImage, and archive installs, and updates of npm and uv tools, were run to completion on Ubuntu 24.04 (x64). On ARM64, the build, automated tests, CLI, `deb` install and removal, and app window were checked on an Ubuntu 24.04 virtual machine in GitHub Actions. The window was checked on a virtual display only; nobody has used it on a real GNOME or KDE desktop yet. dnf and rpm are not supported. See [docs/design.md](docs/design.md#지원-플랫폼) (Korean) for what was checked.

## Quick Start

### Desktop App

| Task | Action |
|---|---|
| Scan and check updates | Click `Check for updates` in the top bar on first launch |
| Selective update | Check `Update available` or `Just released` items (or `Select all`) → bottom bar `Review updates` → verify method, file, checks, and rollback before running |
| Update a single app | Select an app → `Update this app` at the top right of the details → review, then run (apps checked in the list stay checked) |
| Filter by impact | Turn on `Low`, `Medium`, `High`, or `Unknown` next to the source tabs (more than one is fine) |
| Update a running app | `Close and include in update` in the review window → answer if the app asks about unsaved work → run the update once it's closed |
| Stop updating | `Stop after this one` in the progress window → `Continue with the remaining n` in the results |
| npm · uv tools | Open the `npm · uv` tab → check a tool with an update → `Review updates` → verify the command and install location before running |
| Confirm a winget ID | Select an app that isn't linked → `Find winget ID` in the details → read the version and any caution → `Confirm this ID` |
| Uninstall an app | Select an app → `Uninstall...` at the bottom of the details (also in the right-click menu) → review the method, location, and undo option before running |
| Create a diagnostics file | `Create diagnostics file` at the bottom of `Settings` or on a failed result → check the files and hidden details → `Choose where to save` (the folder opens when it's done) |
| Security-fix evidence | Select an entry marked `Security fix` → read the reason at the top of the detail pane → expand `Evidence` |
| Manual registration & unknown source | Click `Add app` or drag and drop an exe/folder (never moves, runs, or deletes files); inspect signature states under `Unknown source` |
| Change display language | Open `Settings` → `Language`, choose Korean, English, or Japanese, then click `Save` (applies to CLI too; use `--lang` for a single run) |

| Shortcut | Action |
|---|---|
| `↑` / `↓` | Move selection |
| `/` | Focus search box |
| `Enter` | Open release page (or open detail view in a narrow window) |
| `Esc` | Clear search or close detail view |

### CLI

```powershell
# Scan installed software (no network requests)
appkeep scan --json

# Check GitHub releases, winget upgrades, and security data
appkeep check --json

# Override display language for one run
appkeep --lang en list --outdated

# Filter outdated items or entries with security data
appkeep list --outdated --json
appkeep list --security --json

# Inspect one entry
appkeep show sample-app-1a2b3c4d --json

# Create an update plan, then execute with plan_id (no "update all" flag)
appkeep update sample-app-1a2b3c4d --json
appkeep update sample-app-1a2b3c4d --plan plan-0123456789ab --yes --progress-json --json

# Review an uninstall plan (running it needs the plan ID and --yes)
appkeep uninstall sample-app-1a2b3c4d --json

# See what a diagnostics file would contain, then save it
appkeep diagnose
appkeep diagnose --out appkeep-diagnostics.zip
```

The commands are the same on Linux. New apt versions come from the package lists on your PC, so refresh them first if they are old.

```bash
# Download the apt package lists again (asks for your sudo password)
appkeep refresh-index
appkeep check
appkeep list --source apt --outdated
```

See [docs/cli.md](docs/cli.md) (Korean) for the full command table, options, `--lang` rules, JSON `_i18n` code fields, exit codes, `schema_version` history, and data storage paths.

## Reference

<details>
<summary><strong>Outbound requests &amp; privacy</strong></summary>

| Target | Values sent | When |
|---|---|---|
| npm registry (`registry.npmjs.org`) · PyPI (`pypi.org`) | Name and installed version of tools installed from that registry (one request per tool) | `check` · `Check for updates` |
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

<details>
<summary><strong>Security label &amp; verification limits</strong></summary>

- **No security information does not mean there are no vulnerabilities.** Not covered, no data, lookup failed, and pending are reported separately.
- **Checksum (SHA-256) verification catches file corruption and transit tampering only; it does not prevent attacks from a compromised publisher account or a malicious release uploaded directly.**
- **Install scripts of npm and uv tools**: A package's install scripts may run during an update. Tools installed from another registry, git, or a local folder are not updated.
- **Limits of updates that remove the current version first**: If the package information can't be read, AppKeep says so, and you should back up what you need first. If an app is removed, AppKeep shows how to reinstall it but doesn't restore it for you.
- **Resume limits**: Downloads start over if you close and reopen AppKeep. The size and progress of files that winget, npm, and uv download themselves aren't shown.
- **Diagnostics file limits**: Only secrets in known formats are hidden, so open the ZIP and check it before you share it.
- **Apps AppKeep doesn't close**: Games, apps with anti-cheat, Windows components, drivers, and runtimes such as Python. Close them yourself, then update. Services are stopped only when they clearly belong to the app and AppKeep has administrator rights.
- **Uninstall limits**: Settings and saved files may remain, and AppKeep does not look for leftover folders. Only portable apps moved to the Recycle Bin can be restored. Drivers, runtimes, and Windows components are blocked.
- **winget ID limits**: winget matches by name, so a preview package (Beta, Nightly) can also match. Confirming the wrong one may switch your app to that edition on the next update, so such matches carry a caution.
- **Linux limits**: Security information isn't checked for distribution packages. apt packages and apps installed from a `.deb` can't be rolled back. To get administrator rights from the app, your desktop needs a program that shows the password prompt (a PolicyKit authentication agent).
- Security information and update impact tiers (`Low impact`, `Medium impact`, `High impact`, `Unknown impact`) are independent. `High impact` apps are excluded from `Select all` even for a security fix (unless `High` is the only impact filter turned on).
- A maker calling a release a security fix never triggers `Security fix` or shortens the 3-day `Just released` waiting period.
- See [docs/security-data.md](docs/security-data.md) (Korean) for remaining limits (dependencies not scanned, 9 supported winget products, latest 100 GitHub advisories, npm GHSA/origin caveats).

</details>

<details>
<summary><strong>Detailed documentation (Korean)</strong></summary>

| Document | Contents |
|---|---|
| [docs/cli.md](docs/cli.md) | CLI conventions, exit codes, commands and examples, `schema_version` history, data paths (Korean) |
| [docs/security-data.md](docs/security-data.md) | Security data sources, outbound values, logs and diagnostics files, label meanings, limits (Korean) |
| [docs/design.md](docs/design.md) | Stack and alternatives considered, design references, detailed feature behavior (Korean) |
| [docs/glossary.md](docs/glossary.md) | Korean, English, and Japanese terminology table, writing rules, locale file layout (Korean) |

</details>

## Building from Source

Requires Rust 1.97+ (edition 2024), Node.js 20+ (22.18+ for `npm test` and `npm run check:screens`), and the Windows WebView2 Runtime.

On an ARM64 PC, the same commands produce ARM64 binaries. You also need the MSVC ARM64 build tools from Visual Studio and `clang` (LLVM) on your PATH.

```powershell
# (Optional) Limit parallel build jobs and separate build output
$env:CARGO_BUILD_JOBS = "12"
$env:CARGO_TARGET_DIR = "<output-dir>"

# Install dependencies, build frontend, and build workspace
npm install --no-audit --no-fund
npm run build
cargo build --workspace

# Run automated tests
cargo test --workspace
npm test

# Layout check (after npm run build, uses Edge without a window)
npm run check:screens

# Build release binaries
cargo build --release -p appkeep-cli
cargo build --release -p appkeep-desktop --features tauri/custom-protocol
```

Without `CARGO_TARGET_DIR`, release binaries appear in `.\target\release\`. Launch the desktop app with:

```powershell
.\target\release\appkeep-desktop.exe
```

### Linux

Install these packages first on Ubuntu 24.04. The AppImage and `deb` may not run on distributions older than the one they were built on.

```bash
# Packages needed to build
sudo apt install build-essential curl file libssl-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf xdg-utils

# Install dependencies and run automated tests
npm install --no-audit --no-fund
npm run build
cargo test --workspace
npm test

# CLI
cargo build --release -p appkeep-cli

# Desktop app (deb and AppImage)
npx tauri build --bundles deb,appimage
```

The results appear in `target/release/appkeep`, `target/release/bundle/deb`, and `target/release/bundle/appimage`. For `npm run check:screens`, set `BROWSER_PATH` to the executable of a Chromium-based browser.

```bash
# Install and remove the deb
sudo apt install ./target/release/bundle/deb/AppKeep_*.deb
sudo apt remove app-keep

# Run the AppImage
chmod +x target/release/bundle/appimage/AppKeep_*.AppImage
./target/release/bundle/appimage/AppKeep_*.AppImage
```

## Contributing Translations

The English and Japanese translations have not been reviewed by native speakers. UI and CLI strings live under `locales/<lang>` (`ko`, `en`, `ja`), and terminology rules are in [docs/glossary.md](docs/glossary.md) (Korean). After editing strings, verify missing keys and placeholders with:

```powershell
cargo test -p appkeep-i18n
```

## License

MIT License ([LICENSE](LICENSE)). The bundled Pretendard font subset is licensed under SIL OFL 1.1 ([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt)).
