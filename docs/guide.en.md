# User guide

[Back to README](../README.en.md) · [한국어](guide.md)

## What you can do in the app

| Task | Action |
|---|---|
| Scan and check updates | Click `Check for updates` in the top bar on first launch |
| Selective update | Check `Update available` or `Just released` items (or `Select all`) → bottom bar `Review updates` → verify method, file, checks, and rollback before running |
| Update a single app | Select an app → `Update this app` at the top right of the details → review, then run (apps checked in the list stay checked) |
| Filter by impact | Turn on `Low`, `Medium`, `High`, or `Unclassified` next to the source tabs (more than one is fine) |
| Update a running app | `Close and include in update` in the review window → answer if the app asks about unsaved work → run the update once it's closed |
| Stop updating | `Stop after this one` in the progress window → `Continue with the remaining n` in the results |
| npm · uv tools | Open the `npm · uv` tab → check a tool with an update → `Review updates` → verify the command and install location before running |
| Confirm a winget ID | Select an app that isn't linked → `Find winget ID` in the details → read the version and any caution → `Confirm this ID` |
| Uninstall an app | Select an app → `Uninstall...` at the bottom of the details (also in the right-click menu) → review the method, location, and undo option before running |
| See and delete backups | `Settings` → `Backups` → click the bin on a backup, or select several and click `Delete` → confirm |
| Stop keeping backups | `Settings` → turn off `Keep backups after updating` → `Save` (updated portable apps and npm · uv tools can't be rolled back) |
| Create a diagnostics file | `Save diagnostics` at the bottom of `Settings` or on a failed result → check the files and hidden details → `Save` (the folder opens when it's done) |
| Security-fix evidence | Select an entry marked `Security fix` → read the reason at the top of the detail pane → expand `Evidence` |
| Install from a GitHub link | Click `Browse GitHub` in the top bar → `Install from link` → enter the repository and click `Check` → read the version, file, and cautions → `Review install` → read and tick the confirmations → `Install` |
| Install reason and setup notes | Select an app → `Add install reason` or `Add setup note` under `Setup` in the details → fill it in and click `Save` (notes only; the app's settings aren't changed) |
| Find new apps | Click `Browse GitHub` in the top bar → choose `Trending`, `New`, `Popular`, or `All` → filter by category and system → `Review and install` → continue as with `Install from link` |
| Choose the version to install | In `Install from link`, check a repository → `Choose another version` → pick one (turn on `Show prereleases` for prereleases) → `Review install` |
| Switch to another version | Select an app → `Choose another version` in the details → pick one → `Review change` → read the warnings, then run (older versions work for portable apps only) |
| Pin or unpin a version | Select an app → `Keep this version` in the details; `Unpin` to undo |
| Update PatchCrab | `Settings` → `Check for PatchCrab updates` → check the version and file, then click `Update` → restart or install when asked |
| Sort the list | Choose `Status`, `Name`, or `Recently added` under `Sort` above the list (`Recently added` shows a date on each row) |
| Check for updates in the background | `Settings` → turn on `Check for updates in the background` under `Update notifications` (off by default) → if you change `Check every`, click `Save` |
| Manual registration & unknown source | Click `Add app` or drag and drop an exe/folder (never moves, runs, or deletes files); inspect signature states under `Unknown source` |
| Change display language | Open `Settings` → `Language`, choose Korean, English, or Japanese, then click `Save` (applies to CLI too; use `--lang` for a single run) |

| Shortcut | Action |
|---|---|
| `↑` / `↓` | Move selection |
| `/` | Focus search box |
| `Enter` | Open release page (or open detail view in a narrow window) |
| `Esc` | Clear search or close detail view |

## Command line

```powershell
# Scan installed apps (no GitHub/npm/PyPI checks; on Windows, winget itself contacts its sources)
pcrab scan --json

# Check GitHub releases, winget upgrades, and security data
pcrab check --json

# Override display language for one run
pcrab --lang en list --outdated

# Filter outdated items or entries with security data
pcrab list --outdated --json
pcrab list --security --json

# Inspect one entry
pcrab show sample-app-1a2b3c4d --json

# Create an update plan, then execute with plan_id (no "update all" flag)
pcrab update sample-app-1a2b3c4d --json
pcrab update sample-app-1a2b3c4d --plan plan-0123456789ab --yes --progress-json --json

# Review an uninstall plan (running it needs the plan ID and --yes)
pcrab uninstall sample-app-1a2b3c4d --json

# List releases, switch to one of them, and keep it (shows a plan, runs nothing)
pcrab releases sample-app-1a2b3c4d --json
pcrab update sample-app-1a2b3c4d --to v1.4.0 --pin --json

# Keep the installed version, or undo it
pcrab pin sample-app-1a2b3c4d --reason "2.0 breaks my plugin" --json
pcrab pin sample-app-1a2b3c4d --undo --json

# Browse GitHub apps, then check one before installing
pcrab discover --feed popular --category media --json
pcrab inspect owner/repo --repo-id 123456789 --json

# See what a diagnostics file would contain, then save it
pcrab diagnose
pcrab diagnose --out pcrab-diagnostics.zip
```

The commands are the same on Linux. New apt versions come from the package lists on your PC, so refresh them first if they are old.

```bash
# Download the apt package lists again (asks for your sudo password)
pcrab refresh-index
pcrab check
pcrab list --source apt --outdated
```

See [docs/cli.md](cli.md) (Korean) for the full command table, options, `--lang` rules, JSON `_i18n` code fields, exit codes, `schema_version` history, and data storage paths.

## Features

- **Unified multi-source detection**: Scans HKLM 64/32-bit and HKCU uninstall entries, winget packages, `%LOCALAPPDATA%\Programs` plus user-added portable folders, global npm packages, and uv tools. Entries managed by both winget and GitHub are merged into a single row.
- **Evidence-based linking & rename tracking**: Links a GitHub repository only on exact evidence (registry URL, resolved owner URL, NTFS `Zone.Identifier`, or `Downloads` archive stream). Name-similar repositories are shown only as user-confirmed candidates. Tracks GitHub 301/302 transfers and renames.
- **Confirmed winget IDs**: When winget lists an app under another name and doesn't recognize it, PatchCrab finds packages with the same name, compares them with the installed app, and checks for updates only with the ID you confirm. If you link a GitHub repository yourself, a winget package from a different maker is no longer used; `Use winget again` in the details brings it back.
- **Version detection by file hash**: A portable file without version information gets its version from the linked repository when its SHA-256 matches a release file. The match is shown as evidence.
- **Outdated install records**: Apps that update themselves can leave an old version in the install record. If the version of the .exe file is at or above the latest version and clearly belongs to the same product, the app is shown as `Up to date`; if that is uncertain, it is shown as `Needs review`.
- **Verified selective updates & portable rollback**: Pins `winget` upgrades to the planned `--version`, launches GitHub installers visibly with `Zone.Identifier` preserved, and protects portable updates with SHA-256 verification, Authenticode signer checks, user-config preservation (`new-defaults`), backups, and subset-only rollback on failure.
- **Confirm updates that could remove an app**: Some winget updates uninstall the current version before installing the new one. PatchCrab points these out and runs them only after you confirm separately. If an update fails, PatchCrab checks whether the app is still installed and, if it's gone, shows how to reinstall it. Failure reasons follow the official documentation.
- **Close running apps and stop midway**: PatchCrab asks a running app to close only when you click the button, and waits for your answer if the app asks about unsaved work. Force closing needs one more confirmation. While updating several apps, choose `Stop after this one` and continue with the rest later.
- **Keeps the install scope**: Shows whether an app is installed for all users or only for you, and stops updates that would switch the scope or install a second copy. If an update needs administrator rights, or can't run with them, PatchCrab tells you before it starts. You can review just the items that need administrator rights and continue with them.
- **Checks services and drivers**: Shows which services have to stop for an update, stops them only after you confirm, and starts them again even if the update fails. Updates that replace a driver need a separate confirmation, and PatchCrab tells you whether to restart afterwards.
- **Downloads that finish on slow connections**: There is no overall time limit while data keeps arriving, and interrupted downloads resume. PatchCrab shows the download size and any lack of disk space before you start, and can retry only the failed items.
- **Local logs and diagnostics file**: Keeps step-by-step logs of updates and uninstalls on your PC only (up to 5 MB) and creates a diagnostics file you can attach to a report. User name, PC name, and secrets are hidden, and nothing is sent automatically. If PatchCrab closed in the middle of an update, it checks the result and tells you the next time it opens.
- **Update impact filter & `Unknown source` view**: Shows each app as `Low impact`, `Medium impact`, `High impact`, or `Unclassified` (you can change it), and lets you filter by impact and use `Select all`. Updates that uninstall the current version first count as `High impact`. `High impact` is left out of `Select all` unless `High` is the only filter you turned on. Includes an `Unknown source` view sorted with unsigned binaries first, searchable single-line notes (up to 200 chars), and drag-and-drop `Add app`.
- **Downloaded files kept apart**: Installers and older executables left in the Downloads folder are folded into `Downloaded files`, so they aren't mistaken for installed apps. PatchCrab never moves or deletes them.
- **npm & uv tool updates**: Shows installed version, latest version, and publish date for global tools in the same list and updates them together with other apps. It installs the exact version shown and can roll back by reinstalling the previous one. Only tools installed from the public npm registry or PyPI are updated.
- **apt, flatpak, and snap on Linux (preview)**: Lists only the packages you installed yourself, not the ones that came with the distribution. If packages you didn't select would change or be removed, PatchCrab shows them first and asks for a separate confirmation. It asks for administrator rights only for the one command that needs them. AppImages, archives, single executables, and `.deb` files from GitHub are updated too.
- **Install from a GitHub link**: Shows the repository's state, the latest release, the file for your PC, and how it can be verified, then downloads and installs only after you review the plan. New releases, files that can't be verified, unsigned files, and administrator rights each need a separate confirmation. The install reason and the release you installed are recorded in the details.
- **Browse GitHub**: Lists GitHub apps by trending, new, and popular. Each card shows the full repository name, stars, category, systems, and file types, and points out repositories less than 30 days old. The list is downloaded only when you open this view and the saved one is more than 24 hours old, and it doesn't use your GitHub rate limit. When you install, everything is checked again on GitHub, including the repository's ID.
- **Choose and pin versions**: Install or switch to a release other than the latest. Portable apps can also go back to an older version after a backup. A pinned app isn't updated until you unpin it, but a security fix still shows in the list and details, and the background check notifies you about it once.
- **Self-update**: Checks for new PatchCrab versions and updates only with a file whose SHA-256 has been verified. It picks the file that matches how you installed it: installer, portable ZIP, `deb`, or AppImage. It never updates on its own.
- **Background check (off by default)**: When you turn it on, PatchCrab checks at the interval you set (6–168 hours, 24 by default) and only shows a notification; it doesn't install anything. It registers with Windows Task Scheduler or a systemd user timer on Linux, and turning it off removes the entry.
- **Uninstall**: Runs the registered uninstaller, Windows Installer, or winget, or moves a portable app to the Recycle Bin. You review one app at a time, and PatchCrab then checks whether it is really gone.
- **Confirmed security-fix indicator (secondary feature)**: Labels `Security fix` only when an available update resolves a confirmed vulnerability and floats those entries to the top of `Update available`. The detail pane shows the reason and collapsible `Evidence` (IDs, severity, vulnerable range, fixed version, source, check time, link).
- **Offline-first UI & agent-friendly CLI**: Renders with locally bundled assets (Pretendard subset woff2 and `lucide-react`) with no CDN or webfont requests. The shared-core `pcrab` CLI supports `--json` (`schema_version: "2.0"`), `--dry-run`, and structured exit codes.
- **Korean, English, and Japanese support**: Both the desktop app and CLI support Korean, English, and Japanese. They follow your Windows display language by default (falling back to English for other languages), and you can switch in `Settings` → `Language` or with CLI `--lang`. Repository descriptions, release notes, security advisory titles, and winget output stay in their original text.

## Where files are kept

| Item | Details |
|---|---|
| Runtime | Windows: WebView2 Runtime<br>Linux: WebKitGTK 4.1 (installed with the `deb`, bundled in the AppImage) |
| Config path | Windows: `%APPDATA%\PatchCrab\config.json`<br>Linux: `~/.config/patchcrab/config.json` |
| Data path | Windows: `%LOCALAPPDATA%\PatchCrab`<br>Linux: `~/.local/share/patchcrab` and `~/.cache/patchcrab`<br>(overridable via `PATCHCRAB_DATA_DIR`) |
| Log path | Windows: `%LOCALAPPDATA%\PatchCrab\logs`<br>Linux: `~/.local/share/patchcrab/logs`<br>(safe to delete once the app is closed) |

- The installer puts the app and the CLI in `%LOCALAPPDATA%\Programs\PatchCrab`, which is separate from the settings and data above.
- The Windows installer asks whether to add the `pcrab` command to your PATH. If you don't choose it, PATH isn't changed. The `deb` installs `/usr/bin/pcrab`.
- If WebView2 is missing, the installer downloads it from Microsoft, which is the only time installing needs the internet. The portable ZIP doesn't install it but shows where to get it.
- PatchCrab isn't updated together with other apps. Update it separately with `Check for PatchCrab updates` or `pcrab self-update`. It only installs stable versions, and your settings and history are kept.
- If a self-update was interrupted and the app won't open, open a terminal in the PatchCrab folder and run `.\bin\pcrab.exe self-update`. It restores the previous version.
- If you use the portable ZIP and turned on the background check, turn it off before deleting the folder. Otherwise the scheduled task stays behind.
- Uninstall from Windows `Settings` → `Apps`. Your settings, history, and backups are kept. To delete them too, select the option in the uninstaller and confirm once more.
- If you used the portable ZIP, delete the folder you extracted, and delete the folders above if you no longer need the data. Without the backups, portable apps you updated can't be rolled back.

## What was checked in the previews

> [!NOTE]
> **Windows ARM64 support is a preview.** The build, automated tests, CLI, and app window were checked on a Windows 11 ARM64 virtual machine in GitHub Actions. Nobody has used it on a real ARM64 PC yet, and no app update or uninstall has been run to completion there. See [docs/design.md](design.md#지원-플랫폼) (Korean) for what was checked.

> [!NOTE]
> **Linux support is a preview.** Updates and uninstalls of apt, flatpak, snap, AppImage, and archive installs, and updates of npm and uv tools, were run to completion on Ubuntu 24.04 (x64). On ARM64, the build, automated tests, CLI, `deb` install and removal, and app window were checked on an Ubuntu 24.04 virtual machine in GitHub Actions. The window was checked on a virtual display only; nobody has used it on a real GNOME or KDE desktop yet. dnf and rpm are not supported. See [docs/design.md](design.md#지원-플랫폼) (Korean) for what was checked.

## Limits

- **No security information does not mean there are no vulnerabilities.** Not covered, no data, lookup failed, and pending are reported separately.
- **Checksum (SHA-256) verification catches file corruption and transit tampering only; it does not prevent attacks from a compromised publisher account or a malicious release uploaded directly.**
- **Install scripts of npm and uv tools**: A package's install scripts may run during an update. Tools installed from another registry, git, or a local folder are not updated.
- **Limits of updates that remove the current version first**: If the package information can't be read, PatchCrab says so, and you should back up what you need first. If an app is removed, PatchCrab shows how to reinstall it but doesn't restore it for you.
- **Resume limits**: Partial downloads are kept for 7 days and resume after you reopen PatchCrab. They start over when PatchCrab runs as administrator or the server doesn't support resuming. The size and progress of files that winget, npm, and uv download themselves aren't shown.
- **Diagnostics file limits**: Only secrets in known formats are hidden, so open the ZIP and check it before you share it.
- **Apps PatchCrab doesn't close**: Games, apps with anti-cheat, Windows components, drivers, and runtimes such as Python. Close them yourself, then update. Services are stopped only when they clearly belong to the app and PatchCrab has administrator rights.
- **Uninstall limits**: Settings and saved files may remain, and PatchCrab does not look for leftover folders. Only portable apps moved to the Recycle Bin can be restored. Drivers, runtimes, and Windows components are blocked.
- **winget ID limits**: winget matches by name, so a preview package (Beta, Nightly) can also match. Confirming the wrong one may switch your app to that edition on the next update, so such matches carry a caution.
- **Older version limits**: An older version may not open settings or data saved by a newer one. Apps installed with an installer or a `.deb` can't switch directly; uninstall them, then install the older release.
- **Browse GitHub limits**: Being on the list doesn't mean the files were checked. Read the verification and cautions in the install window before you decide.
- **Linux limits**: Security information isn't checked for distribution packages. apt packages and apps installed from a `.deb` can't be rolled back. To get administrator rights from the app, your desktop needs a program that shows the password prompt (a PolicyKit authentication agent).
- Security information and update impact tiers (`Low impact`, `Medium impact`, `High impact`, `Unclassified`) are independent. `High impact` apps are excluded from `Select all` even for a security fix (unless `High` is the only impact filter turned on).
- A maker calling a release a security fix never triggers `Security fix` or shortens the 3-day `Just released` waiting period.
- See [Security data and outbound values](security-data.en.md) for remaining limits (dependencies not scanned, 9 supported winget products, latest 100 GitHub advisories, npm GHSA/origin caveats).
