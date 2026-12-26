/**
 * @file icons.mjs
 * @brief SVG 원본에서 앱 아이콘(PNG, ICO)을 만듦
 *
 * 24px까지는 선이 굵은 `icon-small.svg`로, 그보다 크면 `icon.svg`로 그린다. 외부 패키지 없이 창 없는 Edge를 쓴다.
 * 사용: node scripts/icons.mjs
 * Edge가 기본 위치에 없으면 환경 변수 `BROWSER_PATH`에 Chromium 계열 브라우저의 경로를 넣는다.
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

const ICONS = path.join(import.meta.dirname, "../src-tauri/icons");
const ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256];
const PNG_FILES = { "32x32.png": 32, "128x128.png": 128, "icon.png": 512 };
const browser = process.env.BROWSER_PATH ?? path.join(process.env["ProgramFiles(x86)"] ?? "", "Microsoft/Edge/Application/msedge.exe");

const sources = Object.fromEntries(
  ["icon", "icon-small"].map((name) => [name, `data:image/svg+xml;base64,${fs.readFileSync(path.join(ICONS, `${name}.svg`)).toString("base64")}`]),
);
const sizes = [...new Set([...ICO_SIZES, ...Object.values(PNG_FILES)])];
const work = fs.mkdtempSync(path.join(os.tmpdir(), "patchcrab-icons-"));
const page = path.join(work, "draw.html");
fs.writeFileSync(
  page,
  `<body><script type="module">
const sources = ${JSON.stringify(sources)};
for (const size of ${JSON.stringify(sizes)}) {
  const image = new Image();
  image.src = sources[size <= 24 ? "icon-small" : "icon"];
  await image.decode();
  const canvas = Object.assign(document.createElement("canvas"), { width: size, height: size });
  canvas.getContext("2d").drawImage(image, 0, 0, size, size);
  document.body.append(Object.assign(document.createElement("p"), { id: "s" + size, textContent: canvas.toDataURL("image/png") }));
}
</script></body>`,
);
const dom = execFileSync(
  browser,
  ["--headless=new", "--disable-gpu", "--no-first-run", `--user-data-dir=${path.join(work, "profile")}`, "--virtual-time-budget=10000", "--dump-dom", pathToFileURL(page).href],
  { encoding: "utf8", maxBuffer: 1 << 26, stdio: ["ignore", "pipe", "ignore"] },
);
fs.rmSync(work, { recursive: true, force: true, maxRetries: 25, retryDelay: 200 });
const drawn = Object.fromEntries([...dom.matchAll(/<p id="s(\d+)">data:image\/png;base64,([^<]+)<\/p>/g)].map(([, size, data]) => [size, Buffer.from(data, "base64")]));
const missing = sizes.filter((size) => !drawn[size]);
if (missing.length) throw new Error(`그리지 못한 크기: ${missing.join(", ")}`);

Object.entries(PNG_FILES).forEach(([name, size]) => fs.writeFileSync(path.join(ICONS, name), drawn[size]));

// ICO: 머리글 6바이트, 크기마다 16바이트, 그 뒤에 PNG를 그대로 이어 붙인다.
const header = Buffer.alloc(6 + 16 * ICO_SIZES.length);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(ICO_SIZES.length, 4);
ICO_SIZES.reduce((offset, size, i) => {
  const at = 6 + 16 * i;
  // 256은 한 바이트에 들어가지 않아 0으로 적는다.
  header.writeUInt8(size % 256, at);
  header.writeUInt8(size % 256, at + 1);
  header.writeUInt16LE(1, at + 4);
  header.writeUInt16LE(32, at + 6);
  header.writeUInt32LE(drawn[size].length, at + 8);
  header.writeUInt32LE(offset, at + 12);
  return offset + drawn[size].length;
}, header.length);
fs.writeFileSync(path.join(ICONS, "icon.ico"), Buffer.concat([header, ...ICO_SIZES.map((size) => drawn[size])]));
console.log(`ICO ${ICO_SIZES.join(", ")}px, PNG ${Object.values(PNG_FILES).join(", ")}px`);
