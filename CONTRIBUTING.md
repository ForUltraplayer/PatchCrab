# 참여 안내

[README로 돌아가기](README.md) · [English](CONTRIBUTING.en.md)

## 문제 제보와 제안

| 하려는 일 | 방법 |
|---|---|
| 업데이트, 삭제, 되돌리기, 확인이 잘못됨 | [버그 제보](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=bug.yml). 실패한 결과에서 `문제 정보 복사`를 눌러 붙이면 버전과 환경, 코드가 모두 들어갑니다. |
| 있으면 하는 기능, 불편한 점 | [기능 제안](https://github.com/ForUltraplayer/PatchCrab/issues/new?template=feature.yml) |
| Mac에서 시험 | 기능 제안 양식에 쓸 수 있는 Mac의 종류와 macOS 버전을 적어 주세요. |
| 보안 문제 | 이슈로 올리지 말고 [보안 제보 방법](SECURITY.md)을 따라 주세요. |

이슈는 누구나 볼 수 있습니다. 비밀번호, 토큰, 개인 경로를 적지 말고, 진단 파일은 올리기 전에 열어서 확인하세요.

## 코드 변경

1. 큰 변경은 먼저 이슈로 방향을 맞춥니다. 자동 업데이트, 예약 실행, 상시 실행은 넣지 않습니다.
2. 실제 프로그램을 바꾸지 않고 시험합니다. 자동 테스트는 가짜 winget과 임시 폴더를 쓰며, 직접 실행해 볼 때는 `PATCHCRAB_DATA_DIR`에 빈 폴더를 지정합니다.
3. 화면이나 CLI의 문구를 바꾸면 한국어, 영어, 일본어를 함께 고치고 [용어집](docs/glossary.md)을 따릅니다. README, 사용 안내, 보안 자료 문서, 이 문서는 한국어판과 영어판을 함께 고칩니다.
4. `cargo test --workspace`, `npm run build`, `npm test`가 통과하는지 확인합니다. 화면을 바꿨으면 `npm run check:screens`도 실행합니다.
5. 이름, 메일, 실제 프로그램 목록 같은 개인 정보가 코드, 시험 자료, 화면 그림에 들어가지 않게 합니다.

판정과 실행 방식의 이유는 [docs/design.md](docs/design.md)에, 배포 절차는 [docs/releasing.md](docs/releasing.md)에 있습니다.

## 소스에서 빌드
Rust 1.97+ (edition 2024), Node.js 20+(`npm test`와 `npm run check:screens`는 22.18+), Windows WebView2 런타임이 필요합니다.

ARM64 PC에서는 같은 명령으로 ARM64용 실행 파일을 만듭니다. Visual Studio의 ARM64용 MSVC 빌드 도구와 `clang`(LLVM)이 추가로 필요하며, `clang`은 PATH에 있어야 합니다.

```powershell
# (선택) 병렬 빌드 수와 출력 폴더 분리
$env:CARGO_BUILD_JOBS = "12"
$env:CARGO_TARGET_DIR = "<출력 폴더>"

# 의존성 설치 · 프런트엔드 빌드 · 워크스페이스 빌드
npm install --no-audit --no-fund
npm run build
cargo build --workspace

# 자동 테스트
cargo test --workspace
npm test

# 화면 배치 점검 (npm run build 뒤, 창 없는 Edge 사용)
npm run check:screens

# 릴리스 빌드
cargo build --release -p patchcrab-cli
cargo build --release -p patchcrab-desktop --features tauri/custom-protocol
```

`CARGO_TARGET_DIR`를 지정하지 않았다면 릴리스 빌드 결과물은 `.\target\release\`에 생성되며 아래 명령으로 데스크톱 앱을 실행합니다.

```powershell
.\target\release\patchcrab-desktop.exe
```

### Linux

Ubuntu 24.04에서 아래 패키지를 먼저 설치합니다. AppImage와 `deb`는 빌드한 배포판보다 오래된 배포판에서 실행되지 않을 수 있습니다.

```bash
# 빌드에 필요한 패키지
sudo apt install build-essential curl file libssl-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf xdg-utils

# 의존성 설치 · 자동 테스트
npm install --no-audit --no-fund
npm run build
cargo test --workspace
npm test

# CLI
cargo build --release -p patchcrab-cli

# 데스크톱 앱과 CLI (deb · AppImage)
npm run package
```

결과물은 `target/release/pcrab`, `target/release/bundle/deb`, `target/release/bundle/appimage`에 생성됩니다. `npm run check:screens`는 `BROWSER_PATH`에 Chromium 계열 브라우저의 실행 파일을 지정해야 합니다.

```bash
# deb 설치 · 삭제
sudo apt install ./target/release/bundle/deb/PatchCrab_*.deb
sudo apt remove patch-crab

# AppImage 실행
chmod +x target/release/bundle/appimage/PatchCrab_*.AppImage
./target/release/bundle/appimage/PatchCrab_*.AppImage
```

### 배포 파일

아래 명령은 지금 PC의 운영체제와 CPU에 맞는 배포 파일을 `release` 폴더에 만듭니다. Windows에서는 설치 파일과 무설치 ZIP, Linux에서는 `deb`와 AppImage가 나옵니다.

```powershell
npm run package
```

외부 라이브러리의 라이선스 고지(`THIRD-PARTY.txt`)는 이때 만들어 배포 파일에 넣습니다. 고지만 만들려면 `node scripts/notices.mjs <파일>`을 실행합니다.

## 번역 참여
영어와 일본어 번역은 원어민 검토를 받지 않았습니다. 문구는 `locales/<언어>`(`ko`, `en`, `ja`)에 있으며 용어 기준은 [docs/glossary.md](docs/glossary.md)를 따릅니다. 문구를 수정한 뒤 아래 명령으로 누락된 키와 자리표시 불일치를 확인합니다.

```powershell
cargo test -p patchcrab-i18n
```
