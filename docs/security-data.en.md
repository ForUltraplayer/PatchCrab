# Security data and outbound values

[Back to README](../README.en.md) · [한국어](security-data.md)

## Data sources and what is sent

| Target | Data | Values sent | How it is judged |
|---|---|---|---|
| npm tools | npm registry security advisories (`registry.npmjs.org`), latest version | Tool name and installed version (one request per tool) | Installed version compared with the vulnerable range |
| uv tools | PyPI vulnerability data per version (`pypi.org`), latest version | Tool name and installed version (one request per tool) | PyPI's vulnerability list for that version |
| Apps linked to GitHub | Repository information and releases (`api.github.com`) | Repository name (`owner/repo`)<br>If the install record has only the maker's address: repository names built from the maker name and app name | Installed version compared with the release version |
| List of winget apps | Package list read by `winget list` | Whatever `winget` sends itself | New version reported by winget |
| Apps linked to GitHub | Repository security advisories (`api.github.com`) | Repository name (`owner/repo`) | Compared only when the version range can be read exactly |
| winget apps | CISA KEV (`www.cisa.gov`), NVD (`services.nvd.nist.gov`) | CISA: nothing<br>NVD: CVE IDs only | NVD version ranges, only for products in the `kev_map.rs` table |
| Actively exploited | CISA KEV list | Nothing (the full list is downloaded and matched on your PC) | Shown only when the ID matches a confirmed vulnerability above |
| How winget updates | Official winget package repository (`raw.githubusercontent.com/microsoft/winget-pkgs`) | ID and new version number of winget packages that have an update (part of the address) | `UpgradeBehavior`, install scope, and required permissions from the package manifest<br>Nothing is sent if winget already has a copy |
| flatpak apps (Linux) | Configured remotes (flathub and others) | What `flatpak remote-ls --updates` sends to the remote | New version only, no security information |
| snap packages (Linux) | Snap store | What `snapd` sends when it asks for new versions | New version only, no security information |
| apt packages (Linux) | Package lists on your PC | `check`: nothing<br>`refresh-index` or `Refresh package lists`: what `apt-get update` sends to the repositories | New version only, no security information |
| Repository candidate search | GitHub Search API (`api.github.com`) | Name of the app being searched | Sent only when you click or run `suggest`, never linked automatically |
| Browse GitHub list | List file in a public repository (`raw.githubusercontent.com/ForUltraplayer/patchcrab-catalog`) | Nothing (the whole list is downloaded and filtered on your PC) | Downloaded only when you open `Browse GitHub` or run `discover` and the saved list is over 24 hours old, or when you ask for the latest list · compared with installed apps by repository ID |

- The full list of installed apps is never sent at once, and computer name, user name, and install paths are never sent.
- Browser download history and browsing history are not read.
- winget ID candidates are looked up only when you click `Find winget ID` or run `suggest --winget`; the app name is passed to `winget search --source winget`.
- Every request sends the program name and version (`PatchCrab/<version>`) as `User-Agent`.
- There is no PatchCrab server and no usage statistics.

### When lookups happen

- New versions and security data are looked up when you run `check` or click `Check for updates`.
- Right after you link a repository or change the package to compare, new versions and security data are looked up for that app.
- Planning an update may also request winget package information not read during the check, the release's checksum file, and the GitHub release of the installed version.
- A repository's name and owner are checked once every 24 hours; releases are looked up on every check. Planning an update or an install checks the repository again even within 24 hours.
- The list of releases is requested only when you click `Choose another version` or run `releases`. The repository's security advisories are also requested to see whether the version you chose has known vulnerabilities.
- `winget` may contact its own sources on `scan` and `check`, `Check for updates`, finding or confirming a winget ID, running an update or uninstall, and verifying the result.
- While checking, the ID of each winget package with a new version is passed to `winget list --id <ID> --exact`.
- Security data is kept for 24 hours. If it can't be fetched again, the previous data is shown with the time it was checked.
- NVD allows 5 requests per 30 seconds without an API key, so one check looks up at most 5 and the next check continues with the rest.
- GitHub release checks run first. If 10 or fewer requests remain, security advisories are not requested.

### Downloads

- Files to update are downloaded only when you run an update or a rollback.
- Updating an app from GitHub downloads the chosen release file from `github.com`.
- Updating a winget package makes `winget` download the file.
- While winget downloads with WinINet, PatchCrab sends one size-only request (`HEAD`) per file to the same address to show the total size. The request carries only the PatchCrab name and version (`User-Agent`).
- Updating or rolling back npm and uv tools makes `npm` and `uv` download packages from their own registries.
- A package's install scripts may run while npm and uv tools are updated.
- On Linux, updating apt, flatpak, or snap packages makes each manager download from its configured repositories. PatchCrab does not change repository settings.

### Values not sent or saved

- Versions judged by file hash are compared on your PC, and the hash is not sent.
- Names of tools confirmed to be installed from another registry in the npm settings, git, a local folder, or a file URL are not sent to the npm registry or PyPI.
- The GitHub token comes from `gh auth token`, is used in memory only, and is not saved to files or logs.
- Local logs and diagnostics files are never sent automatically.

## Local logs and diagnostics files

| Item | Location | Created |
|---|---|---|
| Logs | Windows: `%LOCALAPPDATA%\PatchCrab\logs\*.jsonl`<br>Linux: `~/.local/share/patchcrab/logs/*.jsonl` | While the app or CLI runs |
| Copies of winget logs | `%LOCALAPPDATA%\PatchCrab\logs\winget\*.log` | When a winget command fails, or the new version can't be confirmed after an update |
| Diagnostics file (ZIP) | Where you choose | Only when you use `Save diagnostics` or run `pcrab diagnose --out` |

| Diagnostics file contents | File |
|---|---|
| Versions of PatchCrab, Windows, WebView2, winget, npm, and uv, display language, permissions, summary of settings<br>Linux: distribution name and version, kernel, versions of apt, flatpak, and snap | `system.json` |
| Version of the app with the problem, install type, scope, location, update source | `apps.json` |
| That app's latest plan (chosen file, other candidates, why it was blocked) | `plan.json` |
| That app's history | `history.json` |
| Logs of that app and that run | `log.jsonl`, `winget/*.log` |
| Summary of all apps (only with `--all-apps`) | `all-apps.json` |

| Hidden | Shown as |
|---|---|
| Windows and Linux user name, PC name, domain name | `<user>`, `<computer>`, `<domain>` |
| User SID, email address | `<sid>`, `<email>` |
| Tokens, passwords, keys, authorization headers, cookies, user info and query in addresses | `<redacted>` |
| Internal addresses, server and share names of shared folders | `<internal>`, `<server>`, `<share>` |
| Folder names outside Windows, Program Files, ProgramData, and user folders, and OneDrive folder names of company accounts | `<folder>` |
| GitHub repositories not confirmed to be public | `<repo>` |
| Tools installed from somewhere other than the public npm registry or PyPI | `<private>` |

- Notes, where downloaded files came from, and command lines of other processes are not put in logs or diagnostics files.
- If there is no app with a problem, only `system.json` and logs that don't belong to a particular app are included.
- Secrets that aren't in a known format, and people's names that a program writes into an error message, may not be hidden. Open the ZIP and check it before you send it.
- A hidden folder keeps only the drive, file name, and folder depth, for example `D:\<folder>\<folder>\app.exe`.
- Folder names inside Windows, Program Files, ProgramData, and user folders, and all file names, are kept.
- If a path in a sentence ends with a folder name containing spaces, the end of the name may remain because PatchCrab can't tell where it stops.
- On Linux, names under `/home`, `/media`, `/run/media`, and `/run/user` and folder names inside the home folder are hidden, while system folder names such as `/usr` and `/opt` are kept. PC names set by the distribution, such as `localhost` or `ubuntu`, are not hidden.
- Names are hidden in paths and sentences, but not in JSON field names and fixed codes, winget package IDs, registry names, app names, release file names, or versions. With an account called `admin` or a PC called `MSI`, `running_as_admin` and `MSI.Afterburner` stay as they are.
- A folder name that ends like an extension, such as `.com` or `.old`, and is followed by a space may be read as a file and remain.
- A two-letter English name attached to `=`, as in `user=js`, may remain.
- Names of two characters or fewer are hidden only when separated by path separators, quotes, or spaces. They remain when a Korean particle is attached, as in `민수의`, or when they are part of a package ID, as in `Acme.go`.

### How to delete

1. Close PatchCrab and any running `pcrab` command.
2. Delete `%LOCALAPPDATA%\PatchCrab\logs` on Windows or `~/.local/share/patchcrab/logs` on Linux. It is created again on the next run.
3. Delete diagnostics files where you saved them.

```powershell
Remove-Item -Recurse "$env:LOCALAPPDATA\PatchCrab\logs"
```

```bash
rm -r ~/.local/share/patchcrab/logs
```

- Update history (`history.json`) is not in this folder, so it remains.

## What the labels mean

| Item | Details |
|---|---|
| `Security fix` in the list | Only confirmed vulnerabilities that an available update resolves<br>Sorted to the top of `Update available` |
| Evidence in the details | Reason and collapsed `Evidence` (IDs, severity, version range, fixed version, source, check time, link) |
| Relation to update impact | Security information and impact (`Low impact`, `Medium impact`, `High impact`, `Unclassified`) are independent<br>`Unclassified` (`tier: one_by_one`, `unclassified: true`) is selected and updated like `Medium impact`<br>Only `High impact` is left out of `Select all` (included when `High` is the only impact filter) |
| Shorter 3-day wait | A release stays `Just released` for 3 days<br>It moves to `Update available` at once if it fixes a vulnerability that is actively exploited or rated high or above |
| What the maker writes | A release note claim alone does not show `Security fix` or shorten the wait (a malicious release can claim it) |
| External text | Advisory titles and vulnerable version ranges are shown as written, not translated<br>Release notes and external descriptions render as plain text without running HTML, scripts, or links; only `https://` links open in the default browser |
| Shown in details only | Vulnerabilities an update doesn't resolve, advisories not confirmed to apply, the maker's statement, no information |

## Limits and cautions

| Item | Details |
|---|---|
| "No information" | Does not mean there are no vulnerabilities<br>Not covered, no data, lookup failed, and pending (data not yet looked up) are shown separately |
| Sub-packages | Only the tool's own vulnerabilities are checked, not packages installed with it |
| winget coverage | Only 9 products in the `kev_map.rs` table (7-Zip, WinRAR, Notepad++, Git, WPS Office, TeamViewer, Chrome, Firefox including ESR, Thunderbird) and vulnerabilities listed in KEV |
| Distribution packages (Linux) | Vulnerabilities of apt, flatpak, and snap packages are not looked up; shown as not covered |
| GitHub security advisories | Latest 100 per repository<br>Apps compared by the version in the release file name are not compared, because the advisory uses a different version format<br>Free-form ranges that can't be read are shown as `May affect the installed version` |
| Actively exploited npm issues | npm advisories have no CVE ID, so they are confirmed only when KEV lists the same GHSA ID |
| Where npm tools came from | No record of git or archive installs is kept<br>A version missing from the registry is shown as another source (not detectable if name and version both match) |
| Checksum (SHA-256) verification | Catches only file corruption and tampering in transit<br>Does not stop a compromised maker account or a malicious release uploaded directly |
