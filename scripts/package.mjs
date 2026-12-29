/**
 * @file package.mjs
 * @brief 이 PC의 운영체제와 CPU에 맞는 배포 파일을 만들고 배포 이름으로 모음
 *
 * Windows: 설치 파일(NSIS)과 무설치 ZIP. Linux: deb와 AppImage. 모두 앱과 라이선스 고지를 넣고, AppImage를 뺀 나머지에는 CLI도 넣는다.
 * 이름의 규칙은 PatchCrab이 자신의 배포 파일을 하나로 고를 수 있는지 확인하는 `crates/patchcrab-core/tests/product.rs`와 같아야 한다.
 * 사용: node scripts/package.mjs [결과 폴더(기본 release)]
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fixDebVersion } from "./deb-version.mjs";
import { writeNotices } from "./notices.mjs";

const ROOT = path.join(import.meta.dirname, "..");
const OUT = path.resolve(process.argv[2] ?? path.join(ROOT, "release"));
const WINDOWS = process.platform === "win32";
const ARCH = process.arch;
const run = (command, args, options = {}) => execFileSync(command, args, { cwd: ROOT, stdio: "inherit", ...options });
const read = (file) => JSON.parse(fs.readFileSync(path.join(ROOT, file), "utf8"));

if (!["win32", "linux"].includes(process.platform) || !["x64", "arm64"].includes(ARCH)) {
  throw new Error(`배포하지 않는 환경임: ${process.platform} ${ARCH}`);
}

const NAME = read("src-tauri/tauri.conf.json").productName;
const meta = JSON.parse(execFileSync("cargo", ["metadata", "--format-version", "1", "--no-deps", "--locked"], { cwd: ROOT, encoding: "utf8" }));
const VERSION = meta.packages.find((p) => p.name === "patchcrab-desktop").version;
const RELEASE = path.join(meta.target_directory, "release");
const exe = (name) => (WINDOWS ? `${name}.exe` : name);
const CLI = path.join(RELEASE, exe("pcrab"));
const APP = path.join(RELEASE, exe("patchcrab-desktop"));

/** 실행 파일의 CPU. 다른 CPU용으로 빌드한 것을 잘못된 이름으로 내보내지 않게 한다. */
function cpuOf(file) {
  const bytes = fs.readFileSync(file);
  const machine = WINDOWS ? bytes.readUInt16LE(bytes.readUInt32LE(0x3c) + 4) : bytes.readUInt16LE(18);
  return { 0x8664: "x64", 0xaa64: "arm64", 0x3e: "x64", 0xb7: "arm64" }[machine] ?? `0x${machine.toString(16)}`;
}

run("cargo", ["build", "--release", "--locked", "-p", "patchcrab-cli"]);

// tauri.conf.json에 바로 적으면 이 파일들이 없는 개발 빌드가 실패하므로, 모아 둔 뒤 `--config`로 더한다.
const stage = path.join(ROOT, "src-tauri/bundle");
fs.rmSync(stage, { recursive: true, force: true });
const licenses = path.join(stage, "licenses");
fs.mkdirSync(path.join(stage, "bin"), { recursive: true });
fs.mkdirSync(licenses, { recursive: true });
fs.copyFileSync(CLI, path.join(stage, "bin", exe("pcrab")));
fs.copyFileSync(path.join(ROOT, "LICENSE"), path.join(licenses, "LICENSE.txt"));
fs.copyFileSync(path.join(ROOT, "LICENSES/Pretendard-OFL.txt"), path.join(licenses, "Pretendard-OFL.txt"));
const notices = writeNotices(path.join(licenses, "THIRD-PARTY.txt"));
console.log(`라이선스 고지: 패키지 ${notices.packages}개, 원문 ${notices.texts}개`);

const config = `src-tauri/bundle.${WINDOWS ? "windows" : "linux"}.json`;
run(process.execPath, ["node_modules/@tauri-apps/cli/tauri.js", "build", "--ci", "--bundles", WINDOWS ? "nsis" : "deb,appimage", "--config", config, "--", "--locked"]);

for (const file of [CLI, APP]) {
  if (cpuOf(file) !== ARCH) throw new Error(`${file}: ${cpuOf(file)}용임. ${ARCH}용이어야 함`);
}

/** 이전 판의 결과가 남아 있어도 이번 버전의 파일만 가져온다. */
function bundled(folder, ending) {
  const found = fs.readdirSync(path.join(RELEASE, "bundle", folder)).filter((name) => name.startsWith(`${NAME}_${VERSION}_`) && name.endsWith(ending));
  if (found.length !== 1) throw new Error(`${folder}: ${ending} 파일이 하나가 아님: ${found.join(", ")}`);
  return path.join(RELEASE, "bundle", folder, found[0]);
}

fs.mkdirSync(OUT, { recursive: true });
const target = (rest) => path.join(OUT, `${NAME}_${VERSION}_${rest}`);
const made = WINDOWS
  ? [[bundled("nsis", "-setup.exe"), target(`windows_${ARCH}-setup.exe`)]]
  : [
      [bundled("deb", ".deb"), target(`linux_${ARCH}.deb`)],
      [bundled("appimage", ".AppImage"), target(`linux_${ARCH}.AppImage`)],
    ];
made.filter(([from]) => from.endsWith(".deb")).forEach(([from]) => fixDebVersion(from, VERSION));
made.forEach(([from, to]) => fs.copyFileSync(from, to));
const files = made.map(([, to]) => to);

if (WINDOWS) {
  const work = fs.mkdtempSync(path.join(OUT, ".zip-"));
  const folder = path.join(work, NAME);
  fs.cpSync(stage, folder, { recursive: true });
  fs.copyFileSync(APP, path.join(folder, "patchcrab-desktop.exe"));
  const zip = target(`windows_${ARCH}_portable.zip`);
  fs.rmSync(zip, { force: true });
  // Windows에 든 tar는 확장자를 보고 ZIP으로 만든다. Git의 tar는 만들지 못하므로 위치를 정해 부른다.
  run(path.join(process.env.SystemRoot, "System32/tar.exe"), ["-a", "-c", "-f", zip, "-C", work, NAME]);
  fs.rmSync(work, { recursive: true, force: true });
  files.push(zip);
}
files.forEach((file) => console.log(`${path.basename(file)} ${fs.statSync(file).size.toLocaleString("en")} bytes`));
