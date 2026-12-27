# Contributing

[Back to README](README.en.md) · [한국어](CONTRIBUTING.md)

## Reports and ideas

| What you want to do | How |
|---|---|
| An update, uninstall, rollback, or check went wrong | [Report a bug](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=bug.yml). `Copy problem details` on the failed result includes the version, environment, and codes. |
| Something is missing or awkward | [Suggest a feature](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=feature.yml) |
| Test on a Mac | Use the feature form and tell us which Mac and macOS version you have. |
| A security problem | Don't open an issue. Follow the [security policy](SECURITY.md). |

Issues are public. Leave out passwords, tokens, and personal paths, and open a diagnostics file to check it before you attach it.

## Changing the code

1. For a large change, agree on the direction in an issue first. Automatic updates, scheduled runs, and background services won't be added.
2. Test without changing real apps. The automated tests use a fake winget and temporary folders. When you run PatchCrab yourself, point `PATCHCRAB_DATA_DIR` to an empty folder.
3. If you change text in the app or CLI, change Korean, English, and Japanese together and follow the [glossary](docs/glossary.md) (Korean). Update the Korean and English versions of the README, the user guide, the security data document, and this document together.
4. Make sure `cargo test --workspace`, `npm run build`, and `npm test` pass. If you changed the screens, run `npm run check:screens` too.
5. Keep personal information such as names, email addresses, and real app lists out of code, test data, and screenshots.

The reasons behind decisions are in [docs/design.md](docs/design.md) (Korean), and the release steps are in [docs/releasing.md](docs/releasing.md) (Korean).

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
cargo build --release -p patchcrab-cli
cargo build --release -p patchcrab-desktop --features tauri/custom-protocol
```

Without `CARGO_TARGET_DIR`, release binaries appear in `.\target\release\`. Launch the desktop app with:

```powershell
.\target\release\patchcrab-desktop.exe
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
cargo build --release -p patchcrab-cli

# Desktop app and CLI (deb and AppImage)
npm run package
```

The results appear in `target/release/pcrab`, `target/release/bundle/deb`, and `target/release/bundle/appimage`. For `npm run check:screens`, set `BROWSER_PATH` to the executable of a Chromium-based browser.

```bash
# Install and remove the deb
sudo apt install ./target/release/bundle/deb/PatchCrab_*.deb
sudo apt remove patch-crab

# Run the AppImage
chmod +x target/release/bundle/appimage/PatchCrab_*.AppImage
./target/release/bundle/appimage/PatchCrab_*.AppImage
```

### Release files

This command creates the release files for the operating system and CPU of your PC in the `release` folder: an installer and a portable ZIP on Windows, a `deb` and an AppImage on Linux.

```powershell
npm run package
```

It also creates the third-party license notices (`THIRD-PARTY.txt`) and puts them in the release files. To create only the notices, run `node scripts/notices.mjs <file>`.

## Contributing Translations
The English and Japanese translations have not been reviewed by native speakers. UI and CLI strings live under `locales/<lang>` (`ko`, `en`, `ja`), and terminology rules are in [docs/glossary.md](docs/glossary.md) (Korean). After editing strings, verify missing keys and placeholders with:

```powershell
cargo test -p patchcrab-i18n
```
