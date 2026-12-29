/**
 * @file deb-version.test.mjs
 * @brief 시험판 deb의 내부 버전 시험. 실제로 다시 묶는 것은 dpkg가 있는 PC에서만 확인함
 */
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { debVersion, fixDebVersion } from "./deb-version.mjs";

test("시험판만 ~로 적는다", () => {
  assert.equal(debVersion("0.2.0-rc.1"), "0.2.0~rc.1");
  assert.equal(debVersion("0.2.0"), "0.2.0");
});

test("다시 묶은 시험판은 정식판보다 낮고 내용은 그대로이다", { skip: spawnSync("dpkg-deb", ["--version"]).status !== 0 }, () => {
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "patchcrab-deb-test-"));
  const [folder, file] = [path.join(work, "pkg"), path.join(work, "a.deb")];
  fs.mkdirSync(path.join(folder, "DEBIAN"), { recursive: true });
  fs.mkdirSync(path.join(folder, "usr/bin"), { recursive: true });
  fs.writeFileSync(path.join(folder, "usr/bin/pcrab"), "cli", { mode: 0o755 });
  const pack = (version) => {
    fs.writeFileSync(path.join(folder, "DEBIAN/control"), `Package: patch-crab\nVersion: ${version}\nArchitecture: amd64\nMaintainer: x\nDescription: x\n`);
    execFileSync("dpkg-deb", ["--root-owner-group", "--build", folder, file], { stdio: "ignore" });
  };
  const field = (name) => execFileSync("dpkg-deb", ["--field", file, name], { encoding: "utf8" }).trim();
  const files = () => execFileSync("dpkg-deb", ["--contents", file], { encoding: "utf8" });

  pack("0.2.0-rc.1");
  const before = files();
  fixDebVersion(file, "0.2.0-rc.1");
  assert.equal(field("Version"), "0.2.0~rc.1");
  assert.equal(files(), before);
  execFileSync("dpkg", ["--compare-versions", field("Version"), "lt", "0.2.0"]);
  assert.notEqual(spawnSync("dpkg", ["--compare-versions", "0.2.0-rc.1", "lt", "0.2.0"]).status, 0);

  pack("0.2.0");
  const same = fs.readFileSync(file);
  fixDebVersion(file, "0.2.0");
  assert.deepEqual(fs.readFileSync(file), same);
  assert.throws(() => fixDebVersion(file, "0.3.0-rc.1"));
  fs.rmSync(work, { recursive: true });
});
