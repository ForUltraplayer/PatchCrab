<p align="center">
  <img src="src-tauri/icons/icon.png" alt="AppKeep" width="96" height="96">
</p>

<h1 align="center">AppKeep</h1>

<p align="center">
  <strong>A Windows update tracker that lists installed apps and new releases from GitHub, portable folders, winget, npm, and uv in one place</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D4" alt="Windows 10/11 x64">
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

AppKeep is a Windows desktop app and CLI (`appkeep`) that brings installed software and new versions from GitHub releases, portable folders, winget packages, and global npm/uv tools into one unified list.

As an optional indicator, it marks a row with `보안 수정` (security fix) only when an available update resolves a confirmed vulnerability in the installed version. It is not a security suite or antivirus and does not aim to audit every vulnerability.

![AppKeep Preview](docs/preview.png)

> [!NOTE]
> **User-selected updates only**: AppKeep updates only the items you explicitly select and confirm. It has no auto-update, scheduled tasks, or background daemon.

## Highlights

- **Unified multi-source detection**: Scans HKLM 64/32-bit and HKCU uninstall entries, winget packages, `%LOCALAPPDATA%\Programs` plus user-added portable folders, global npm packages, and uv tools. Entries managed by both winget and GitHub are merged into a single row.
- **Evidence-based linking & rename tracking**: Links a GitHub repository only on exact evidence (registry URL, resolved owner URL, NTFS `Zone.Identifier`, or `Downloads` archive stream). Name-similar repositories are shown only as user-confirmed candidates. Tracks GitHub 301/302 transfers and renames.
- **Verified selective updates & portable rollback**: Pins `winget` upgrades to the planned `--version`, launches GitHub installers visibly with `Zone.Identifier` preserved, and protects portable updates with SHA-256 verification, Authenticode signer checks, user-config preservation (`new-defaults`), backups, and subset-only rollback on failure.
- **Update impact tiers & `출처 모름` view**: Categorizes apps as `Low impact` (`영향 작음`), `Medium impact` (`영향 보통`), `High impact` (`영향 큼`), or `Unknown impact` (`영향 모름`) with manual overrides. Includes an `출처 모름` (unknown origin) view sorted with unsigned binaries first, searchable single-line notes (up to 200 chars), and drag-and-drop `직접 등록` (manual registration).
- **npm & uv lookup with copyable commands**: Shows installed version, latest version, and publish date for global tools in the same list. AppKeep never updates npm or uv tools directly; it provides an exact-version command to copy.
- **Confirmed security-fix indicator (secondary feature)**: Labels `보안 수정` only when an available update resolves a confirmed vulnerability and floats those entries to the top of `업데이트 있음` (outdated). The detail pane shows the reason and collapsible `근거` (evidence: IDs, severity, vulnerable range, fixed version, source, check time, link).
- **Offline-first UI & agent-friendly CLI**: Renders with locally bundled assets (Pretendard subset woff2 and `lucide-react`) with no CDN or webfont requests. The shared-core `appkeep` CLI supports `--json` (`schema_version: "2.0"`), `--dry-run`, and structured exit codes.

## Installation

No prebuilt release binaries are published yet. Follow [Building from Source](#building-from-source) to compile `appkeep-desktop.exe` and `appkeep.exe`.

| Item | Details |
|---|---|
| OS | Windows 10/11 (x64) |
| Runtime | Windows WebView2 Runtime |
| Config path | `%APPDATA%\AppKeep\config.json` |
| Data path | `%LOCALAPPDATA%\AppKeep` (overridable via `APPKEEP_DATA_DIR`) |

## Quick Start

### Desktop App

The current application UI is in Korean; Korean labels below are paired with English descriptions.

| Task | Action |
|---|---|
| Scan and check updates | Click `새로 확인` (Refresh) in the top bar on first launch |
| Selective update | Check `업데이트 있음` (outdated) or `새로 나옴` (recent) items → bottom bar `업데이트 확인` (review update) → verify method, file, checks, and rollback before running |
| npm · uv tools | Open the `npm · uv` tab → select a tool with an update → click `명령 복사` (copy command) → run it in your terminal, then click `새로 확인` |
| Security-fix evidence | Select an entry marked `보안 수정` → read the reason at the top of the detail pane → expand `근거` (evidence) |
| Manual registration & unknown origin | Click `직접 등록` (register manually) or drag and drop an exe/folder (never moves, runs, or deletes files); inspect signature states under `출처 모름` |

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

# Filter outdated items or entries with security data
appkeep list --outdated --json
appkeep list --security --json

# Inspect one entry
appkeep show sample-app-1a2b3c4d --json

# Create an update plan, then execute with plan_id (no "update all" flag)
appkeep update sample-app-1a2b3c4d --json
appkeep update sample-app-1a2b3c4d --plan plan-0123456789ab --yes --progress-json --json
```

See [docs/cli.md](docs/cli.md) (Korean) for the full command table, options, exit codes, `schema_version` history, and data storage paths.

## Reference

<details>
<summary><strong>Outbound requests &amp; privacy</strong></summary>

| Target | Values sent | When |
|---|---|---|
| npm registry (`registry.npmjs.org`) · PyPI (`pypi.org`) | Name and installed version of tools installed from that registry (one request per tool) | `check` · `새로 확인` |
| GitHub advisories (`api.github.com`) | Linked repository name (`owner/repo`) | `check` · `새로 확인` |
| CISA KEV (`www.cisa.gov`) | None (full list downloaded and matched locally) | `check` · `새로 확인` |
| NVD (`services.nvd.nist.gov`) | CVE IDs only (max 5 per check) | `check` · `새로 확인` |
| GitHub Search API (`api.github.com`) | App name being searched | User click · `suggest` |

- **Never reads browser download history or browsing history.**
- The installed-app list is never sent in one request. Computer name, user name, and install paths are never sent.
- Names of tools confirmed to come from another registry, git, a local folder, or a file URL are not sent to npm or PyPI.
- GitHub tokens come from `gh auth token` in memory only and are never saved to disk or logs.
- Release notes and external descriptions render as plain text without executing HTML, scripts, or links; only `https://` links open in the default browser.
- See [docs/security-data.md](docs/security-data.md) (Korean) for the full source table, caching, and rate-limit details.

</details>

<details>
<summary><strong>Security label &amp; verification limits</strong></summary>

- **No security information does not mean there are no vulnerabilities.** Not covered, no data, lookup failed, and pending are reported separately.
- **Checksum (SHA-256) verification catches file corruption and transit tampering only; it does not prevent attacks from a compromised publisher account or a malicious release uploaded directly.**
- **Targets never updated directly**: AppKeep does not update global npm or uv tools. Copy the exact-version command and run it in your terminal.
- Security information and update impact tiers (`Low impact`, `Medium impact`, `High impact`, `Unknown impact`) are independent. `High impact` apps are excluded from `모두 선택` (select all) even for a security fix.
- A maker calling a release a security fix never triggers `보안 수정` or shortens the 3-day `새로 나옴` waiting period.
- See [docs/security-data.md](docs/security-data.md) (Korean) for remaining limits (dependencies not scanned, 9 supported winget products, latest 100 GitHub advisories, npm GHSA/origin caveats).

</details>

<details>
<summary><strong>Detailed documentation (Korean)</strong></summary>

| Document | Contents |
|---|---|
| [docs/cli.md](docs/cli.md) | CLI conventions, exit codes, commands and examples, `schema_version` history, data paths (Korean) |
| [docs/security-data.md](docs/security-data.md) | Security data sources, outbound values, label meanings, limits (Korean) |
| [docs/design.md](docs/design.md) | Stack and alternatives considered, design references, detailed feature behavior (Korean) |

</details>

## Building from Source

Requires Rust 1.85+ (edition 2024), Node.js 20+, and the Windows WebView2 Runtime.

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

# Build release binaries
cargo build --release -p appkeep-cli
cargo build --release -p appkeep-desktop --features tauri/custom-protocol
```

Without `CARGO_TARGET_DIR`, release binaries appear in `.\target\release\`. Launch the desktop app with:

```powershell
.\target\release\appkeep-desktop.exe
```

## License

MIT License ([LICENSE](LICENSE)). The bundled Pretendard font subset is licensed under SIL OFL 1.1 ([LICENSES/Pretendard-OFL.txt](LICENSES/Pretendard-OFL.txt)).
