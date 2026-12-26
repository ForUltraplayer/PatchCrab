# 출시 절차

[README로 돌아가기](../README.md)

배포 파일은 GitHub Actions의 `Release draft` 워크플로(`.github/workflows/release.yml`)가 만들고 릴리스 초안까지 올림. 게시는 사람이 초안을 확인한 뒤에 함

## 배포 파일

| 파일 | 내용 |
|---|---|
| `PatchCrab_<버전>_windows_<x64 · arm64>-setup.exe` | NSIS 설치 파일. 앱, `bin\pcrab.exe`, `licenses\` |
| `PatchCrab_<버전>_windows_<x64 · arm64>_portable.zip` | 위와 같은 파일이 든 `PatchCrab` 폴더. 제거 프로그램 없음 |
| `PatchCrab_<버전>_linux_<x64 · arm64>.deb` | 앱, `/usr/bin/pcrab`, 고지 |
| `PatchCrab_<버전>_linux_<x64 · arm64>.AppImage` | 앱과 고지. CLI 없음 |
| `SHA256SUMS.txt` | 위 8개 파일의 SHA-256 |

- 이름은 `scripts/package.mjs`가 정함. 바꾸면 `crates/patchcrab-core/tests/product.rs`의 `release_files`도 같이 바꿔야 함. 이 시험은 PatchCrab이 자신의 릴리스에서 설치 형태마다 파일을 하나로 고르는지 확인함
- 파일 이름에 운영체제와 CPU를 모두 넣어, 설치 형태마다 고를 파일이 하나만 남게 함

## 처음 공개할 때의 순서

공개 저장소가 된 뒤에 배포 파일을 만들어야 함. 개인 계정의 비공개 저장소에서는 빌드 출처 증명을 만들 수 없고, 앱의 `GitHub에 제보하기`가 여는 이슈 화면도 비공개 저장소에서는 다른 사람에게 열리지 않기 때문임

1. `main`에 공개할 내용을 모두 합침
2. `crates/patchcrab-core/src/diagnostics/bundle.rs`의 `REPORTS_OPEN`을 `true`로 바꿈. 빌드할 때 정해지는 값이므로 배포 파일을 만들기 전에 바꿔야 하며, 켜지 않으면 앱에 `GitHub에 제보하기` 버튼이 나오지 않음
3. 아래 `공개하기 전 점검`을 마침
4. 저장소를 공개로 바꿈. 커밋 기록과 이전 이슈, 워크플로 실행 기록도 함께 공개됨. 한 번 공개한 내용은 다시 비공개로 바꿔도 이미 복사되었을 수 있음
5. 저장소 `Settings`의 `Code security`에서 `Private vulnerability reporting`을 켬. 켜지 않으면 `SECURITY.md`의 제보 주소가 열리지 않음
6. 저장소 설명과 주제를 지금 기능에 맞게 바꿈
7. 아래 `버전마다 하는 순서`를 4번부터 따라 함

## 버전마다 하는 순서

1. `Cargo.toml`의 `[workspace.package]`에 있는 `version`을 바꾸고 `cargo check --workspace`로 `Cargo.lock`을 맞춤. 앱, CLI, 설치 파일의 버전은 모두 여기에서 정해짐
2. `CHANGELOG.md`에 `## [<버전>]` 절을 씀. 이 절이 릴리스 설명이 되며, 없으면 워크플로가 멈춤
3. 아래 `공개하기 전 점검`을 마치고 `main`에 합침
4. 워크플로를 실행함. `main`이 아니거나 버전이 `Cargo.toml`과 다르면 아무것도 만들지 않고 끝남

   ```powershell
   gh workflow run release.yml --ref main -f version=0.1.0
   gh run watch
   ```

5. 초안에 파일이 9개 있는지, 설명이 맞는지 확인함

   ```powershell
   gh release view v0.1.0
   gh release download v0.1.0 --dir check
   gh attestation verify check\PatchCrab_0.1.0_windows_x64-setup.exe --repo ForUltraplayer/PatchCrab
   ```

6. 받은 파일을 깨끗한 PC나 가상 머신에서 아래 `설치 확인`대로 확인함
7. 초안을 게시함. 이때 `v<버전>` 태그가 워크플로를 실행한 커밋에 만들어짐

   ```powershell
   gh release edit v0.1.0 --draft=false
   ```

8. 게시한 뒤 README의 릴리스 주소가 열리는지, 설치한 PatchCrab이 목록에서 자신의 저장소와 연결되는지 확인함

- 초안에 문제가 있으면 `gh release delete v0.1.0 --yes`로 초안을 지우고, 고친 뒤 4번부터 다시 함. 지우지 않으면 같은 이름의 초안이 하나 더 생김
- 게시한 버전의 파일은 바꾸지 않음. 이미 받은 사람의 해시와 달라지므로 버전을 올려 새로 냄

## 공개하기 전 점검

| 점검 | 명령 | 통과 기준 |
|---|---|---|
| 자동 시험 | `cargo test --workspace` · `npm run build` · `npm test` | 실패 0건 |
| 화면 | `npm run check:screens` | 문제 0건 |
| README의 화면 그림 | `SCREENS_JOB`을 `ko-preview-1280`, `en-preview-1280`으로 두고 `node scripts/check-screens/run.mjs docs <ko 또는 en>` | 지금 화면과 같음. 견본 자료만 사용 |
| 비밀 값 | `kingfisher scan . --no-validate --redact` | 실제 비밀 값 0건. `--no-validate`가 없으면 찾은 값을 외부 서비스에 보냄 |
| 의존성 취약점 | `cargo audit` | 배포 파일에 영향이 있는 것 0건 |
| 워크플로 | `zizmor --offline .` | 지적 0건 |
| 개인 정보 | 커밋의 이름과 메일, 화면 그림, 시험 자료 | 실제 이름, 메일, 프로그램 목록 없음 |

## 설치 확인

실제로 쓰는 PC가 아니라 지워도 되는 가상 머신에서 확인함

| 상황 | 확인할 것 |
|---|---|
| 처음 설치 | 설치 화면의 언어. `%LOCALAPPDATA%\Programs\PatchCrab`에 설치됨. 앱이 열리고 첫 화면에 설명이 나옴 |
| PATH를 선택하지 않음 | 사용자 PATH가 설치 전과 같음 |
| PATH를 선택함 | 새 터미널에서 `pcrab --version` 실행됨. 다시 설치하면 선택이 유지됨. 제거하면 그 항목만 빠짐 |
| WebView2 없음 | 설치 파일은 WebView2를 받아 설치함. 무설치 앱은 받을 곳을 안내함 |
| 이전 버전 위에 설치 | 설정과 기록이 남음. 앱이 하나만 등록됨 |
| 앱이나 CLI가 실행 중 | 닫을지 물음. 업데이트나 삭제 중이면 설치하지 않고 멈춤 |
| 제거(선택하지 않음) | `%APPDATA%\PatchCrab`과 `%LOCALAPPDATA%\PatchCrab`이 남음 |
| 제거(자료 삭제 선택) | 한 번 더 물은 뒤 두 폴더를 지움. `아니요`를 고르면 남음 |
| 창 없이 설치(`/S`) | PATH를 바꾸지 않음 |

## 이름을 바꿀 때 고칠 곳

2026-12-26에 AppKeep을 PatchCrab으로 바꾸면서 실제로 고친 곳을 정리한 목록임. 화면과 CLI의 문장은 `{app}`으로 쓰므로 고치지 않았음. 아래를 바꾼 뒤 `cargo test -p patchcrab-core --test product`를 실행하면 서로 같은지와 이전 이름이 남은 파일을 확인할 수 있음

| 대상 | 위치 | 바꿀 때의 영향 |
|---|---|---|
| 제품 이름 | `crates/patchcrab-core/src/product.rs`의 `NAME` · `USER_AGENT` · `locales/<언어>/shared.json`의 `app_name` · `src-tauri/tauri.conf.json`의 `productName` · `publisher` · `copyright` · `index.html`의 `title` · `src-tauri/capabilities/default.json` · `LICENSE` | 배포 파일 이름, 설치 폴더, 시작 메뉴와 제거 목록의 이름이 함께 바뀜. Windows는 이전 이름으로 설치한 앱을 다른 앱으로 보므로 둘 다 남음 |
| 명령어 | `product.rs`의 `COMMAND` · `crates/patchcrab-cli/Cargo.toml`의 `[[bin]]` · `src/main.rs`의 `command(name)`과 안내 명령 · `src/help.rs` · `locales/<언어>/*.json`의 명령 예시 · `src-tauri/installer/hooks.nsh`의 `CLI_NAME` · `src-tauri/bundle.*.json` · `scripts/package.mjs` · 이슈 양식 | 사용자의 스크립트. 짧게 치기 위한 이름이므로 제품 이름과 달라도 됨 |
| 크레이트와 앱의 실행 파일 | `crates/patchcrab-*` 폴더 · 각 `Cargo.toml` · `use patchcrab_core` · `src-tauri`의 `patchcrab-desktop` · `patchcrab_desktop_lib` · `package.json` · 두 잠금 파일 | 사용자에게는 앱의 실행 파일 이름만 보임 |
| 환경 변수 | `PATCHCRAB_*` | 이전 이름은 읽지 않음 |
| 자료 폴더 | `product.rs`의 `DATA_FOLDER` · `hooks.nsh`의 `DATA_FOLDER` · `src/api.ts`의 견본 · 로그 파일 이름(`diagnostics/log.rs`) | 이전 자료를 옮겨야 함. 아래 `자료 폴더 이전` 참조. 다시 바꾸면 `OLD_DATA_FOLDER`를 여러 개로 늘려야 함 |
| 임시 폴더의 앞부분 | `product.rs`의 `PROTECTED_PREFIX` | 이전 앞부분을 `OLD_PROTECTED_PREFIX`에 두어 남은 폴더도 정리함 |
| 식별자 | `src-tauri/tauri.conf.json`의 `identifier` | WebView2 자료 폴더(`%LOCALAPPDATA%\\<식별자>`)가 새로 생기고 이전 폴더는 남음. 화면 테마처럼 다시 고를 수 있는 값만 들어 있어 옮기지 않음 |
| `deb` 패키지 이름 | `product.rs`의 `DEB_PACKAGE`. Tauri가 제품 이름에서 만듦 | apt는 이전 패키지를 다른 패키지로 봄. 공개한 뒤에 바꾸면 이전 이름을 `conflicts`와 `replaces`에 넣음 |
| 저장소 주소 | `product.rs`의 `REPOSITORY` · `tauri.conf.json`의 `homepage` · 루트 `Cargo.toml`의 `repository` · `.github/ISSUE_TEMPLATE/config.yml` · `README*.md` · `CONTRIBUTING*.md` · `SECURITY.md` · `docs/cli.md` | GitHub은 이전 주소를 새 주소로 넘기지만, 이전 이름으로 새 저장소를 만들면 끊김. 로컬의 `origin`도 새 주소로 바꿈 |
| 확인 스크립트와 워크플로 | `.github/scripts/verify-windows.ps1` · `.github/scripts/verify-linux.sh`의 창 제목, 실행 파일, 자료 폴더 · `.github/workflows/*.yml` · `scripts/check-screens` | 바꾸지 않으면 창이나 파일을 찾지 못해 실패함 |
| 문서 | `README*.md` · `docs/*.md` · `CONTRIBUTING*.md` · `SECURITY.md` · `CHANGELOG.md` · 이슈 양식 · 화면 그림 | 조사가 이름의 받침에 맞는지 확인함. PatchCrab은 받침이 있어 `PatchCrab이`, `PatchCrab을`, `PatchCrab으로`로 씀 |

아이콘을 바꿀 때는 `src-tauri/icons`의 원본 `icon.svg`(32px 이상)와 `icon-small.svg`(24px 이하)를 교체하고 `node scripts/icons.mjs`를 실행함. `icon.ico`, `icon.png`, `32x32.png`, `128x128.png`가 다시 만들어지며, 앱, 설치 파일, 제거 프로그램, `deb`, AppImage, README의 로고가 모두 이 파일을 씀

이전 이름은 아래에만 남김

| 위치 | 이유 |
|---|---|
| `crates/patchcrab-core/src/product.rs`의 `OLD_DATA_FOLDER` · `OLD_PROTECTED_PREFIX` | 자료를 옮기고 남은 임시 폴더를 정리하려면 이전 이름을 알아야 함 |
| 이 문서와 `docs/guide*.md` | 이전 폴더의 위치를 안내함 |
| 커밋 기록 | 과거 기록은 고치지 않음 |

### 자료 폴더 이전

앱과 CLI가 시작할 때 이전 이름의 폴더(Windows는 `AppKeep`, Linux는 `appkeep`)가 있으면 지금 이름으로 한 번 옮김(`crates/patchcrab-core/src/old_data.rs`)

| 상황 | 처리 |
|---|---|
| 이전 폴더만 있음 | 폴더의 이름을 바꿈. 파일을 복사하거나 지우지 않음 |
| 새 폴더가 비어 있음 | 빈 폴더를 지우고 이전 폴더를 옮김 |
| 두 폴더가 모두 있음 | 새 폴더를 쓰고 이전 폴더는 그대로 둠. 앱의 배너와 CLI의 표준 오류로 위치를 알림 |
| 옮기지 못함 · 이전 버전이 업데이트하는 중 | 이전 폴더를 그대로 쓰고 알림. 다음에 시작할 때 다시 옮김 |
| 앱과 CLI가 동시에 시작함 | 이름을 바꾸는 데 성공하는 것은 하나뿐이고, 나머지는 옮겨진 폴더를 씀 |
| `PATCHCRAB_DATA_DIR`을 지정함 | 옮기지 않음 |

- 백업은 기록에 적힌 경로가 아니라 실제로 읽은 폴더의 위치를 쓰므로 옮긴 뒤에도 되돌릴 수 있음
- 기록의 안내 문장에 남은 이전 폴더의 경로는 읽을 때 새 위치로 바꿈
- 한계: 이전 버전을 켜 둔 채 옮기면 이전 버전이 이전 이름의 폴더를 새로 만들 수 있음. 이때는 두 폴더가 모두 있다고 알림
