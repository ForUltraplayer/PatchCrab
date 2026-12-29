/**
 * @file deb-version.mjs
 * @brief 시험판 deb의 내부 버전을 Debian의 순서에 맞게 바꿈
 *
 * Debian은 `0.2.0-rc.1`을 `0.2.0`보다 높게, `0.2.0~rc.1`을 낮게 본다. Tauri는 앱의 버전을 그대로 적고 따로 정하는 설정이 없다.
 * 파일 이름은 앱의 버전을 그대로 쓴다.
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const debVersion = (version) => version.replace("-", "~");

/** 정식판이면 그대로 둔다. */
export function fixDebVersion(file, version) {
  const wanted = debVersion(version);
  if (wanted === version) return;
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "patchcrab-deb-"));
  const folder = path.join(work, "deb");
  execFileSync("dpkg-deb", ["--raw-extract", file, folder]);
  const control = path.join(folder, "DEBIAN/control");
  const before = fs.readFileSync(control, "utf8");
  const after = before.replace(`\nVersion: ${version}\n`, `\nVersion: ${wanted}\n`);
  if (after === before) throw new Error(`${file}: 내부 버전이 ${version}이 아님`);
  fs.writeFileSync(control, after);
  execFileSync("dpkg-deb", ["--root-owner-group", "--build", folder, file], { stdio: ["ignore", "ignore", "inherit"] });
  fs.rmSync(work, { recursive: true });
  const shown = execFileSync("dpkg-deb", ["--field", file, "Version"], { encoding: "utf8" }).trim();
  if (shown !== wanted) throw new Error(`${file}: 내부 버전이 ${shown}임. ${wanted}이어야 함`);
}
