# AppKeep

A read-only Windows desktop app and agent-friendly CLI that tracks updates across GitHub-released installers, portable apps, and winget packages in one unified list.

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

## Phase 1 Scope (Read-Only)

- Detects HKLM 64/32-bit and HKCU uninstall registry entries, winget installed/upgradeable packages, `%LOCALAPPDATA%\Programs`, and user-configured portable folders.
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
- Renders release notes safely as plain text without HTML/script execution and opens `https://` links only.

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
- Every command supports `--json` with `schema_version: "1.2"` and stable deterministic `id`s.
  - `1.0` -> `1.1`: added `untracked` status, `summary.untracked`, and candidate fields (`owner`, `latest_release_date`, `strong_match`).
  - `1.1` -> `1.2`: added batch-suggest metadata (`suggest_checked_at`, `suggest_eligible`, `disambiguator`, `latest_release_tag`, `publisher_matched`, `version_matched`, `summary.suggest_*`), preserving existing fields.
- Untrusted GitHub release notes live under `release.release_notes` with `untrusted: true`.
- Mutating commands (`link`, `unlink`, `ignore`, `skip`, `dirs add/remove`) support `--dry-run`.
- Exit codes: `0` ok, `1` general error, `2` usage error, `3` ID not found, `10` updates available, `20` partial check failure (takes precedence over `10`).

```powershell
appkeep scan --json
appkeep check --json
appkeep list --outdated --json
appkeep list --untracked --json
appkeep list --source both --query overlay --json
appkeep show <id> --json
appkeep suggest <id> --json
appkeep suggest --all --json
appkeep suggest --all --limit 10 --no-wait --json
appkeep link <id> owner/repo --dry-run --json
appkeep unlink <id> --dry-run --json
appkeep ignore <id> --json
appkeep skip <id> 2.0.0 --json
appkeep dirs add "C:\Tools" --dry-run --json
```

Data is stored under `%APPDATA%\AppKeep` (config) and `%LOCALAPPDATA%\AppKeep` (inventory, cache, icon cache), overridable via `APPKEEP_DATA_DIR`.

## License

MIT (`LICENSE`). Bundled font license: `LICENSES/Pretendard-OFL.txt`.
