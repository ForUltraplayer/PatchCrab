# AppKeep

A Windows desktop app and agent-friendly CLI that tracks updates across GitHub-released installers, portable apps, winget packages, and global npm/uv tools, and executes user-selected, verified updates safely in one unified list.

> Korean documentation (primary): [README.md](README.md)

## Stack & Alternatives Considered

| Area | Choice | Why | Rejected Alternatives |
|---|---|---|---|
| Architecture | Cargo workspace (`appkeep-core`, `appkeep-cli`, `src-tauri`) | Single source of truth shared by GUI and CLI | Separate GUI/CLI detection logic |
| Desktop shell | Tauri v2 | Small footprint, WebView2 native shell | Electron (larger memory/bundle), egui/D2D (overlay-oriented), WinUI 3 |
| Frontend | React 19, TypeScript, Vite, Tailwind CSS v4 | Offline-first local bundle, zero CDN requests | Remote CDN assets |
| Font & icons | Bundled Pretendard subset woff2, lucide-react | Offline rendering, crisp Hangul and tabular numerals | System fallback variance |
| winget query | `winget list --details --output-locale en-US` | No extra module install, avoids Korean column truncation, detects format drift as explicit errors | Table-width slicing, `Microsoft.WinGet.Client` (not installed), WinGet COM API (higher binding complexity) |

## Design References

- Linear analysis (`VoltAgent/awesome-design-md`, `design-md/linear.app/DESIGN.md`, commit `990a5dcc995de6690a4af28ad65c2cad0b2eb475`, retrieved 2026-12-25): dense 2-pane layout, hairline borders, single accent color, surface elevation steps (marketing typography/colors/logos excluded).
- Raycast analysis (`VoltAgent/awesome-design-md`, `design-md/raycast/DESIGN.md`, commit `990a5dcc995de6690a4af28ad65c2cad0b2eb475`, retrieved 2026-12-25): keyboard-first navigation, search-focused toolbar, shortcut hints (dark-only styling/branding excluded).
- Bundled font: Pretendard subset under SIL OFL 1.1 (`LICENSES/Pretendard-OFL.txt`).

These third-party DESIGN.md files analyze public marketing sites and are used only as principle references.

## Phase 1–2 Scope

- Detects HKLM 64/32-bit and HKCU uninstall registry entries, winget installed/upgradeable packages, `%LOCALAPPDATA%\Programs`, and user-configured portable folders.
- Lists global npm packages and uv tools with installed version, latest version, and publish date in the same list. AppKeep never updates them; it shows an exact-version command to copy. Tools installed from anywhere other than the public npm registry or PyPI are labeled with their origin and not compared.
- Marks a row with `보안 수정` (security fix) only when an available update resolves a confirmed vulnerability in the installed version, and sorts it first within `outdated`. The detail pane shows the reason and collapsed evidence (IDs, severity, ranges, fixed versions, source, check time, source link). See [Security Data & Outbound Requests](#security-data--outbound-requests).
- Links GitHub repos only when concrete evidence exists (registry URL, resolved owner URL, NTFS `Zone.Identifier`, matched `Downloads` archive stream). Name-similar repos appear only as user-confirmed candidates.
- Tracks repository transfers and renames (`owner_changed`, `repo_renamed`) in both GUI and CLI.
- Normalizes `v1.2.3`, `v.3.5.2`, `release-5.3.2`, four-part versions, and prereleases (excluded by default). Incomparable versions are marked `needs_check`, never `up_to_date`.
- Separates releases newer than `min_release_age_days` (default: 3 days) into `recent`.
- Merges matching winget and GitHub entries into a single row and labels management channel (`github`, `winget`, `both`, `unmanaged`).
- Separates `needs_check` (incomparable versions, check failures, and apps with strong GitHub candidates) from collapsed `untracked` (games, drivers, runtimes, Windows components, and unlinked apps; auto-promoted once linked).
- Skips hidden/dot and backup subdirectories (`previous`, `backup`, `runtime`, etc.) during portable scanning so leftover updater backups never duplicate tracked apps; adds `disambiguator` labels when distinct installations share a name.
- Provides user-triggered batch repository discovery (`suggest --all` and UI banner) with explicit notice that app names are sent to GitHub Search API. Excludes games, drivers, runtimes, and Windows components, respects Search API rate limits with progress/cancel/save-and-resume, and never auto-links.
- Promotes a candidate to `strong_match` only when non-archived, has releases, matches repo name exactly, and matches either publisher owner (including `< 100` stars for distinct publisher names) or installed version in release tag history (`>= 20` stars). Name-only popular repos stay weak and collapsed.
- Provides a batch review dialog listing strong candidates side-by-side (app, publisher, repo, stars, latest release) with every checkbox unchecked by default.
- Uses HTTPS only, memory-only tokens from `gh auth token` (fallback to unauthenticated mode), ETag conditional requests, 1-hour caching, and stale-cache fallback on rate limits.
- Treats unexpected `winget` output formats as explicit errors (`winget_error`, `needs_check`, CLI exit code `20`) rather than empty/up-to-date results.
- Renders release notes and external descriptions safely as plain text without HTML/script/link execution and opens `https://` links only.
- Records `Zone.Identifier` provenance for `exe`, `msi`, `msix`, `zip`, and `7z` files in `Downloads` and user-configured portable directories during scans only (no background watcher; strips URL userinfo/query/fragment; caches SHA-256 and archive inner `.exe` lists by size and mtime; preserves records after file deletion).
- Keeps download-record matches strictly as unconfirmed candidates; only user-confirmed links are used for updates (existing registry URL and executable `Zone.Identifier` auto-links are preserved).
- Displays structured origin metadata in the detail pane (origin and evidence, Authenticode signer as origin verification info distinguishing `valid`/`unsigned`/`unchecked`, install date, AppKeep first-seen date, external GitHub/winget descriptions marked `untrusted: true`, and last release date plus `archived` status without labeling old releases as discontinued).
- Provides an `Unknown Origin` view that excludes games, drivers, system components, and user-hidden entries with expandable counts/reasons, keeps signed entries ranked last (`unsigned` -> `unchecked` -> `valid`), and supports per-app single-line notes (<= 200 chars, searchable) and non-destructive manual portable registration/unregistration (file/folder picker or drag-and-drop; never moves, runs, or deletes files).
- Never reads browser download history or browsing history.
- Executes user-selected updates only (no auto-update, scheduled tasks, or "update all" flag): prefers `winget` pinned to the planned `--version` with official `returnCodes.md` exit classification; runs GitHub installers visibly via `ShellExecuteExW` with `Zone.Identifier` preserved (never guessing silent flags) and neutral messaging for unknown non-zero exit codes; updates portable apps with free-space checks, pre-persisted overwrite/add manifests, exact executable name matching, user-config preservation (`new-defaults`), subset-only rollback preserving post-update user data, and explicit rollback-failure paths.
- Uses cache format versioning (`format_version: 2`) to refetch legacy entries lacking `assets`, matches existing installer kind (MSI/EXE) with cross-format warnings, hard-blocks non-executable `.zip` archives/zero-asset releases/non-newer installer filenames, verifies downloads via GitHub `digest` or release checksum files, compares Authenticode signers for both direct installers and extracted ZIP main executables, blocks zip path traversal/symlinks/bombs, guards rollbacks with running-process/path checks and pre-rollback snapshots, preserves corrupt `history.json` files without blocking update results, and protects each app's latest backup during pruning inside the canonical backup root.
- **Security caveat:** Checksum verification catches corruption and transit tampering only; it does not prevent attacks from a compromised publisher account.

## Build & Run

```powershell
$env:CARGO_BUILD_JOBS = "12"
$env:CARGO_TARGET_DIR = "E:\build-cache\appkeep"
npm install --no-audit --no-fund
npm run build
cargo test --workspace
cargo build --release -p appkeep-cli
cargo build --release -p appkeep-desktop --features tauri/custom-protocol
```

Launch the desktop app:

```powershell
& "E:\build-cache\appkeep\release\appkeep-desktop.exe"
```

## CLI Usage

- stdout emits results only; progress, warnings, and errors go to stderr.
- Every command supports `--json` with `schema_version: "2.0"` and stable deterministic `id`s.
  - `1.0` -> `1.1`: added `untracked` status, `summary.untracked`, and candidate fields (`owner`, `latest_release_date`, `strong_match`).
  - `1.1` -> `1.2`: added batch-suggest metadata (`suggest_checked_at`, `suggest_eligible`, `disambiguator`, `latest_release_tag`, `publisher_matched`, `version_matched`, `summary.suggest_*`).
  - `1.2` -> `2.0`: added Phase 2 asset/protection/archive fields (`release.assets`, `protected`, `modified_warning`, `download_archives`, config `protected`/`show_download_archives`/`backup_max_*`).
  - Fields added within `2.0` (version number and existing field meanings unchanged): `package`, `security`, `status_code`, `tool_scan_errors`, `summary.known_exploited`, `summary.vulnerable`, and the `npm`/`uv` values of `management`, `sources`, and `origin.kind`. For npm/uv tools `status_reason` is empty and `status_code` carries the reason.
- Untrusted GitHub release notes (`release.release_notes`) and repository/package descriptions (`descriptions`) include `untrusted: true` and a warning string.
- `show` and `list` JSON expose `origin`, `signature`, `installed_at`, `first_seen_at`, `note`, `descriptions`, `origin_candidates`, `origin_hidden`, `manual_registered`, and `github.archived`.
- Mutating commands (`link`, `unlink`, `ignore`, `skip`, `protect`, `risk`, `note`, `origin-hide`, `register`, `unregister`, `dirs add/remove`) support `--dry-run`.
- `--source github` and `--source winget` include dual-managed (`both`) entries (`--source both` stays for compatibility).
- `update` does not run for npm/uv tools; run the command in `package.update_command` (from `show`) yourself.
- `list --security` returns only entries with security information, ordered known exploited, vulnerable, maker-stated fix, needs check. `security.fixed_by_update` is present when an available update resolves the vulnerability.
- Update risk tiers (`update_risk`): `easy`, `one_by_one`, `when_needed`, with one-line reason and source (`auto` / `user`); unknown apps default to `one_by_one` (`분류 정보 없음`).
- When a drive root (e.g. `C:\`) is added to portable scan directories, real system paths (`Windows`, `Program Files`, `Program Files (x86)`, `ProgramData`, `Users`, `$Recycle.Bin`, `System Volume Information`) are excluded unless a subfolder inside them is added explicitly.
- Exit codes: `0` ok, `1` general error, `2` usage error, `3` ID not found, `10` updates available, `11` confirmation required / plan drift / user cancelled, `12` reboot required, `13` an installed version is vulnerable (`list --security` only, precedes `10` and `20`), `20` partial failure / unverified outcome (precedes `10`, `11`, `12`; for `list --security`, a security lookup failed).
- A failed security lookup never stops the update check or changes the exit code of `check`; the failed source is printed to stderr.

```powershell
appkeep scan --json
appkeep check --json
appkeep list --outdated --json
appkeep list --untracked --json
appkeep list --unknown-origin --json
appkeep note <id> "one-line note" --dry-run --json
appkeep note <id> --clear --json
appkeep origin-hide <id> --dry-run --json
appkeep origin-hide <id> --undo --json
appkeep register "C:\Portable\SampleApp\SampleApp.exe" --dry-run --json
appkeep register "C:\Portable\SampleApp" --repo owner/repo --json
appkeep unregister <id> --dry-run --json
appkeep list --source github --json
appkeep list --risk when-needed --json
appkeep list --source both --query overlay --json
appkeep list --source npm --json
appkeep list --source uv --outdated --json
appkeep list --security --json
appkeep list --security --outdated --json
appkeep show <id> --json
appkeep risk <id> when-needed --dry-run --json
appkeep risk <id> --reset --json
appkeep suggest <id> --json
appkeep suggest --all --json
appkeep suggest --all --limit 10 --no-wait --json
appkeep link <id> owner/repo --dry-run --json
appkeep unlink <id> --dry-run --json
appkeep ignore <id> --json
appkeep skip <id> 2.0.0 --json
appkeep dirs add "C:\Tools" --dry-run --json
appkeep update <id> --json
appkeep update <id> --plan <plan-id> --yes --progress-json --json
# optional confirmation gates: --allow-unverified, --allow-owner-change, --allow-protected, --allow-recent, --allow-version-mismatch
appkeep protect <id> --dry-run --json
appkeep rollback <id> --dry-run --json
appkeep history --limit 20 --json
```

Data is stored under `%APPDATA%\AppKeep` (config) and `%LOCALAPPDATA%\AppKeep` (inventory, `origin-records.json`, cache, `security-cache.json`, icon cache), overridable via `APPKEEP_DATA_DIR`.

## Security Data & Outbound Requests

| Target | Source | Values sent | How it is judged |
|---|---|---|---|
| npm tools | npm advisories and latest version (`registry.npmjs.org`) | Tool name and installed version, one request per tool | Installed version compared with the vulnerable range |
| uv tools | PyPI per-version vulnerability data and latest version (`pypi.org`) | Tool name and installed version, one request per tool | Entries PyPI lists for that exact version |
| GitHub-linked apps | Repository security advisories (`api.github.com`) | Repository name | Compared only when the version range parses exactly |
| winget apps | CISA KEV (`www.cisa.gov`) and NVD (`services.nvd.nist.gov`) | Nothing to CISA; CVE IDs only to NVD | Only products in the `kev_map.rs` table, using NVD version ranges |
| Known exploitation | CISA KEV | Nothing (the full list is downloaded and matched locally) | Shown only when the ID equals a finding above |

- The installed-app list is never sent in one request. Computer name, user name, and install paths are never sent.
- Data is fetched only by `check` or the refresh button and cached for 24 hours. If a refresh fails, the previous data is shown with its time.
- Names of tools confirmed to come from another registry, git, a local folder, or a file URL are not sent to npm or PyPI.
- NVD allows 5 keyless requests per 30 seconds, so one check looks up at most 5 CVEs and the next check continues with the rest.
- GitHub release checks run first; advisories are skipped when 10 or fewer API calls remain.

What the labels mean:

- Security information and update risk tiers are independent. `when_needed` apps are never included in "select all", even for a security fix.
- New releases stay in `recent` for 3 days. A verified fix for a known-exploited or high/critical vulnerability moves to `outdated` without waiting.
- A maker calling a release a security fix never triggers the label or shortens the waiting period, because a malicious release can claim the same.
- Vulnerabilities an update does not resolve, advisories that need a check, maker statements, and "no information" appear only in the detail pane.

Limits:

- "No information" does not mean there are no vulnerabilities. Not covered, no data, and lookup failure are reported separately.
- Only the tool itself is checked, not the dependencies installed with it.
- winget coverage is limited to 7-Zip, WinRAR, Notepad++, Git, WPS Office, TeamViewer, Chrome, Firefox, and Thunderbird, and only to vulnerabilities listed in KEV.
- Only the latest 100 advisories per repository are read. Free-form ranges that cannot be parsed are shown as "needs check".
- npm advisories carry no CVE IDs, so exploitation is detected only when KEV notes list the same GHSA ID.
- npm keeps no record of git or tarball installs. A version missing from the registry is labeled as another origin, but an install with the same name and version cannot be told apart.

## License

MIT (`LICENSE`). Bundled font license: `LICENSES/Pretendard-OFL.txt`.
