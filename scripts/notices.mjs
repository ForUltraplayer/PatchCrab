/**
 * @file notices.mjs
 * @brief 배포 파일에 넣을 외부 라이브러리의 라이선스 고지를 만듦
 *
 * 외부 도구 없이 `cargo metadata`와 `package-lock.json`에서 실행 파일에 들어가는 것만 고르고, 각 패키지에 든 라이선스 원문을 모은다.
 * 사용: node scripts/notices.mjs <저장할 파일>
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const ROOT = path.join(import.meta.dirname, "..");
const LICENSE_FILE = /^(licen[cs]e|copying|notice|unlicense|copyright)/i;

function licenseTexts(folder, listed) {
  const names = fs.readdirSync(folder, { withFileTypes: true }).filter((f) => f.isFile() && LICENSE_FILE.test(f.name)).map((f) => f.name);
  return [...new Set([...names, ...(listed ? [listed] : [])])]
    .sort()
    .map((name) => fs.readFileSync(path.join(folder, name), "utf8").replace(/\r\n/g, "\n").trim())
    .filter(Boolean);
}

/** 앱과 CLI가 실행할 때 쓰는 크레이트. 빌드와 시험에만 쓰는 것은 뺀다. */
function crates() {
  const host = /host: (\S+)/.exec(execFileSync("rustc", ["-vV"], { encoding: "utf8" }))[1];
  const meta = JSON.parse(
    execFileSync("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", host], { cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 28 }),
  );
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const used = new Set();
  const visit = (id) => {
    if (used.has(id)) return;
    used.add(id);
    nodes.get(id).deps.filter((d) => d.dep_kinds.some((k) => k.kind === null)).forEach((d) => visit(d.pkg));
  };
  meta.workspace_members.forEach(visit);
  return meta.packages
    .filter((p) => used.has(p.id) && p.source)
    // 매크로는 빌드할 때만 실행되지만, 만들어 낸 코드가 들어갈 수 있어 빼지 않는다.
    .map((p) => ({
      name: p.name,
      version: p.version,
      license: p.license ?? "see license file",
      source: p.repository ?? `https://crates.io/crates/${p.name}`,
      authors: p.authors.map((a) => a.replace(/\s*<[^>]*>/, "")).filter(Boolean),
      texts: licenseTexts(path.dirname(p.manifest_path), p.license_file),
    }));
}

/** 화면에 들어가는 npm 패키지. tailwindcss는 개발 의존성이지만 기본 스타일이 결과에 들어간다. */
function npmPackages() {
  const lock = JSON.parse(fs.readFileSync(path.join(ROOT, "package-lock.json"), "utf8"));
  return Object.entries(lock.packages)
    .filter(([place, p]) => place && (!p.dev || place === "node_modules/tailwindcss"))
    .map(([place, p]) => {
      const folder = path.join(ROOT, place);
      const info = JSON.parse(fs.readFileSync(path.join(folder, "package.json"), "utf8"));
      const author = typeof info.author === "string" ? info.author : info.author?.name;
      return {
        name: info.name,
        version: p.version,
        license: p.license ?? info.license ?? "see license file",
        source: `https://www.npmjs.com/package/${info.name}`,
        authors: author ? [author.replace(/\s*<[^>]*>.*/, "")] : [],
        texts: licenseTexts(folder),
      };
    });
}

export function writeNotices(target) {
  const packages = [...crates(), ...npmPackages()].sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
  // 같은 원문은 한 번만 적고 번호로 가리킨다.
  const texts = [];
  const numberOf = (text) => {
    const found = texts.indexOf(text);
    return found >= 0 ? found + 1 : texts.push(text);
  };
  const rows = packages.map((p) => {
    const numbers = p.texts.map(numberOf);
    return [
      `${p.name} ${p.version}`,
      `  License: ${p.license}`,
      `  Source: ${p.source}`,
      ...(numbers.length ? [`  License text: ${numbers.map((n) => `[${n}]`).join(" ")}`] : [`  License text: not included in the package. Copyright (c) ${p.authors.join(", ") || `the ${p.name} authors`}`]),
    ].join("\n");
  });
  const line = "=".repeat(78);
  const body = [
    "Third-party software in this program",
    "",
    "This program includes the packages below. Packages that offer a choice of",
    "licenses are listed with all of them.",
    "",
    rows.join("\n\n"),
    ...texts.map((text, i) => `${line}\n[${i + 1}]\n${line}\n\n${text}`),
  ].join("\n\n");
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, `${body}\n`);
  return { packages: packages.length, texts: texts.length, missing: packages.filter((p) => p.texts.length === 0).map((p) => `${p.name} ${p.version} (${p.license})`) };
}

if (process.argv[1] === import.meta.filename) {
  const made = writeNotices(path.resolve(process.argv[2] ?? "THIRD-PARTY.txt"));
  console.log(`패키지 ${made.packages}개, 라이선스 원문 ${made.texts}개`);
  if (made.missing.length) console.log(`패키지에 원문이 없음 ${made.missing.length}개: ${made.missing.join(", ")}`);
}
