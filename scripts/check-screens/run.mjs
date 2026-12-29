/**
 * @file run.mjs
 * @brief 빌드한 화면을 창 없는 브라우저로 열어 배치와 업데이트 창의 동작을 점검하고 캡처를 저장
 *
 * 외부 패키지와 인터넷을 쓰지 않는다. 먼저 `npm run build`를 실행한다.
 * 언어, 테마, 폭, 화면 묶음마다 브라우저를 따로 띄워 두 개씩 동시에 점검한다.
 * 사용: node scripts/check-screens/run.mjs [캡처 폴더] [언어,...] [파일 이름 앞부분]
 * README의 화면 그림은 `SCREENS_JOB`에 `ko-preview-1280`과 `en-preview-1280`을 넣고 캡처 폴더를 `docs`로 해서 다시 만든다.
 * Edge가 기본 위치에 없으면 환경 변수 `BROWSER_PATH`에 Chromium 계열 브라우저의 경로를 넣는다.
 * 다른 빌드를 점검하려면 `SCREENS_DIST`에 그 폴더를, 일부만 점검하려면 `SCREENS_JOB`에 `en-dark-1280-confirm`처럼 넣는다.
 */
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { LANGUAGES } from "../../src/languages.ts";
import { SAMPLES, STAGE2, VERSIONED } from "./sample.mjs";

const [outDir, langArg = LANGUAGES.join(), prefix = "screen"] = process.argv.slice(2);
const DIST = path.resolve(process.env.SCREENS_DIST ?? path.join(import.meta.dirname, "../../dist"));
const LAYOUT = fs.readFileSync(path.join(import.meta.dirname, "layout.js"), "utf8");
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".woff2": "font/woff2" };
const TEXTS = Object.fromEntries(LANGUAGES.map((lang) => [lang, JSON.parse(fs.readFileSync(path.join(import.meta.dirname, `../../locales/${lang}/ui.json`), "utf8"))]));
const SHARED = Object.fromEntries(LANGUAGES.map((lang) => [lang, JSON.parse(fs.readFileSync(path.join(import.meta.dirname, `../../locales/${lang}/shared.json`), "utf8"))]));
const SIZES = [
  [1280, 860],
  [900, 860],
  [560, 860],
];
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

if (!fs.existsSync(path.join(DIST, "index.html"))) {
  console.error("dist/index.html이 없습니다. 먼저 npm run build를 실행하세요.");
  process.exit(2);
}
if (outDir) fs.mkdirSync(outDir, { recursive: true });
// 화면을 그리는 하위 프로세스는 브라우저가 스스로 보통으로 올리므로, 동시에 띄우는 수도 둘로 제한한다.
// 이미 더 낮게 실행했으면 그대로 둔다. 숫자가 클수록 낮다.
const { PRIORITY_BELOW_NORMAL } = os.constants.priority;
if (os.getPriority() < PRIORITY_BELOW_NORMAL) os.setPriority(PRIORITY_BELOW_NORMAL);

if (!process.env.SCREENS_JOB) {
  const jobs = langArg.split(",").flatMap((lang) => [
    ...["light-1280", "light-900", "light-560", "dark-1280", "dark-560"].flatMap((screen) => [`${lang}-${screen}-confirm`, `${lang}-${screen}-rest`, `${lang}-${screen}-feedback`, `${lang}-${screen}-added`, `${lang}-${screen}-versions`]),
    ...SIZES.map(([width]) => `${lang}-linux-${width}`),
  ]);
  const outputs = [];
  const runJob = async (job) => {
    const child = spawn(process.execPath, [import.meta.filename, ...process.argv.slice(2)], {
      env: { ...process.env, SCREENS_JOB: job },
      windowsHide: true,
    });
    let output = "";
    child.stdout.on("data", (data) => (output += data));
    child.stderr.on("data", (data) => (output += data));
    const code = await new Promise((resolve) => child.on("close", resolve));
    return /^통과 /m.test(output) ? { output } : { stopped: `${job} 점검을 마치지 못함(종료 코드 ${code}): ${output.trim()}` };
  };
  const work = async () => {
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      const first = await runJob(job);
      // 브라우저가 답하지 않아 끝까지 못 갔을 때만 한 번 더 한다. 점검에서 찾은 문제는 다시 하지 않는다.
      if (first.stopped) console.log(`다시 실행: ${first.stopped}`);
      const last = first.stopped ? await runJob(job) : first;
      outputs.push(last.output ?? `실패 ${last.stopped}\n`);
    }
  };
  await Promise.all(Array.from({ length: 2 }, work));
  const lines = outputs.join("\n").split(/\r?\n/).filter(Boolean);
  const failed = lines.filter((line) => line.startsWith("실패"));
  failed.sort().forEach((line) => console.log(line));
  const passedTotal = lines.reduce((sum, line) => sum + Number(/^통과 (\d+)건/.exec(line)?.[1] ?? 0), 0);
  console.log(`통과 ${passedTotal}건, 문제 ${failed.length}건`);
  process.exit(failed.length > 0 ? 1 : 0);
}

const server = http.createServer((request, response) => {
  const name = new URL(request.url, "http://localhost").pathname;
  const sample = SAMPLES[/^\/sample-(\w+)\.json$/.exec(name)?.[1]];
  if (sample) {
    response.writeHead(200, { "content-type": "application/json" });
    response.end(JSON.stringify(sample));
    return;
  }
  const file = path.join(DIST, name === "/" ? "index.html" : path.normalize(name));
  fs.readFile(file, (error, body) => {
    response.writeHead(error ? 404 : 200, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream" });
    response.end(error ? "" : body);
  });
});
// Node는 5초 쉰 연결을 닫는다. 통신을 검사하는 보안 프로그램이 사이에 있으면 브라우저가 닫힌 것을 모르고 그 연결로 요청을 보내, 이동의 답이 오지 않을 때가 있다.
server.keepAliveTimeout = 0;
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "patchcrab-screens-"));
const browserPath =
  process.env.BROWSER_PATH ??
  path.join(process.env["ProgramFiles(x86)"] ?? "", "Microsoft/Edge/Application/msedge.exe");
const browser = spawn(
  browserPath,
  // 가려진 창으로 보고 그리기를 멈추면 캡처가 끝나지 않는다.
  // Edge는 새 프로필도 Windows 계정으로 로그인해 사용자의 확장을 내려받는다. 그 확장이 점검 도중에 탭을 열면 캡처의 답이 오지 않으므로 로그인, 동기화, 확장을 모두 끈다.
  ["--headless=new", "--disable-gpu", "--disable-backgrounding-occluded-windows", "--disable-features=CalculateNativeWinOcclusion,msImplicitSignin", "--disable-sync", "--disable-extensions", "--no-first-run", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "about:blank"],
  { stdio: "ignore", windowsHide: true },
);

const portFile = path.join(profile, "DevToolsActivePort");
for (let i = 0; i < 100 && !fs.existsSync(portFile); i++) await sleep(100);
const [debugPort] = fs.readFileSync(portFile, "utf8").split("\n");
const openPages = async () => (await (await fetch(`http://127.0.0.1:${debugPort}/json`)).json()).filter((tab) => tab.type === "page");
const socket = new WebSocket((await openPages())[0].webSocketDebuggerUrl);
await new Promise((resolve) => (socket.onopen = resolve));

let lastId = 0;
const waiting = new Map();
socket.onmessage = (event) => {
  const reply = JSON.parse(event.data);
  waiting.get(reply.id)?.(reply);
  waiting.delete(reply.id);
};
const call = (method, params = {}, seconds = 20) =>
  new Promise((resolve, reject) => {
    const id = ++lastId;
    // 브라우저가 답하지 않을 때가 있어, 끝없이 기다리지 않고 실패로 알린다.
    const timer = setTimeout(() => reject(new Error(`${method}: 브라우저가 ${seconds}초 동안 답하지 않음`)), seconds * 1000);
    waiting.set(id, (reply) => {
      clearTimeout(timer);
      if (reply.error) reject(new Error(JSON.stringify(reply.error)));
      else resolve(reply.result);
    });
    socket.send(JSON.stringify({ id, method, params }));
  });
// 다른 탭이 앞에 열리면 이 탭은 숨은 것으로 처리되어 다음 그림을 그리지 않고, 그리기를 기다리는 점검이 끝나지 않는다.
// 초점이 있는 것처럼 두면 숨지 않는다.
await call("Emulation.setFocusEmulationEnabled", { enabled: true });
/** 창이 최소화되면 위의 설정이 있어도 캡처가 끝나지 않으므로 창을 되돌린다. */
const restoreWindow = async () => {
  const { windowId } = await call("Browser.getWindowForTarget");
  await call("Browser.setWindowBounds", { windowId, bounds: { windowState: "normal" } });
};
const evaluate = async (expression) => {
  const reply = await call("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  if (reply.exceptionDetails) throw new Error(reply.exceptionDetails.exception?.description ?? expression);
  return reply.result.value;
};

const failures = [];
let passed = 0;
const expect = (name, condition, detail = "") => {
  if (condition) passed += 1;
  else failures.push(`${name} ${detail}`);
};

/** Linux 화면에 나오면 안 되는 말 */
const WINDOWS_WORDS = /winget|Windows|\bUAC\b|레지스트리|registry|レジストリ|시작 프로그램|탐색기|Explorer|エクスプローラー|Microsoft|\.exe\b|[A-Z]:\\/i;

/** 다른 요소에 가려지지 않고 화면 안에 보이는지 확인하는 식 */
const seen = (selector) => `(() => {
  const el = document.querySelector(${JSON.stringify(selector)});
  const r = el?.getBoundingClientRect();
  if (!r || r.width < 1 || r.height < 1) return false;
  const top = document.elementFromPoint(r.left + Math.min(r.width / 2, 8), r.top + r.height / 2);
  return Boolean(top) && (el.contains(top) || top.contains(el));
})()`;
const text = (selector) => evaluate(`document.querySelector(${JSON.stringify(selector)})?.innerText ?? ""`);
const click = async (selector) => {
  // 바로 앞에서 누른 결과가 아직 그려지지 않았을 수 있어, 단추가 나올 때까지 3초까지 기다린다.
  const found = await evaluate(`(async () => {
    for (let i = 0; i < 60; i++) {
      const button = document.querySelector(${JSON.stringify(selector)});
      if (button) return button.click(), true;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return false;
  })()`);
  if (!found) throw new Error(`${selector}: 누를 단추가 없음`);
  await sleep(120);
};
const RUN = "dialog[open] .ak-run-btn";
const type = async (selector, value) => {
  await evaluate(`(() => { const e = document.querySelector(${JSON.stringify(selector)}); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(e, ${JSON.stringify(value)}); e.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await sleep(80);
};
const press = async (key) => {
  const codes = { Enter: [13, "\r"], Escape: [27], Tab: [9] };
  const [windowsVirtualKeyCode, text] = codes[key] ?? (key.length === 1 ? [key.charCodeAt(0), key] : []);
  const extra = { ...(windowsVirtualKeyCode && { windowsVirtualKeyCode }), ...(text && { text }) };
  for (const type of ["keyDown", "keyUp"]) await call("Input.dispatchKeyEvent", { type, key, code: key, ...extra });
  await sleep(80);
};
/** 화면이 다시 그려지기 전에 두 번 누르고, 앱에 보낸 명령을 돌려준다. 명령은 끝나지 않은 채로 둔다. */
const doubleClick = (button) =>
  evaluate(`(async () => {
    const sent = [];
    window.__TAURI_INTERNALS__ = { invoke: (command) => (sent.push(command), new Promise(() => {})) };
    const button = ${button};
    button.click();
    button.click();
    await new Promise((resolve) => setTimeout(resolve, 150));
    delete window.__TAURI_INTERNALS__;
    // 상세를 열 때 저절로 보내는 조회는 누른 결과가 아니다.
    return sent.filter((command) => !["preview_uninstall", "get_app_icons", "fetch_winget_description"].includes(command)).join();
  })()`);
/**
 * 앱이 답하는 것처럼 명령마다 정해 둔 값을 돌려준다. 다음 화면을 열 때까지 이어진다.
 * `{ error }`는 실패로 돌려주고, `{ held }`는 `release()`를 부를 때까지 기다렸다가 그 값을 돌려준다.
 */
const answer = (answers) =>
  evaluate(`(() => {
    window.sentCommands = [];
    const answers = ${JSON.stringify(answers)};
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, args) => {
        window.sentCommands.push([command, args]);
        if (answers[command]?.error) throw answers[command].error;
        if (answers[command]?.held) {
          await new Promise((resolve) => (window.releaseHeld = resolve));
          return answers[command].held;
        }
        return answers[command];
      },
    };
  })()`);
const release = async () => {
  await evaluate("window.releaseHeld()");
  await sleep(200);
};
const sent = (command) => evaluate(`window.sentCommands.filter(([name]) => name === ${JSON.stringify(command)}).map(([, args]) => args)`);
/** 링크로 설치하는 단추는 GitHub 둘러보기 화면에 있다. */
const openInstall = async () => {
  await evaluate("[...document.querySelectorAll('.ak-nav')].at(-1).click()");
  await sleep(200);
  await click("[data-testid=open-install]");
};
const count = (selector) => evaluate(`document.querySelectorAll(${JSON.stringify(selector)}).length`);
const BODY = "[data-testid=update-body]";
const BOXES = "dialog[open] .ak-checks input";
const checkedBoxes = () => evaluate(`[...document.querySelectorAll("${BOXES}")].map((e) => Number(e.checked)).join("")`);
const cardOrder = () => evaluate("[...document.querySelectorAll('dialog[open] [id^=update-item-]:not([id$=-body])')].map((e) => e.id.slice(12) || 'plan').join()");
/** 초점이 있는 곳. 카드는 프로그램 이름으로, 확인란은 놓인 카드와 함께 적는다. */
const focused = () =>
  evaluate(`(() => {
    const e = document.activeElement;
    if (e.matches(".ak-run-btn")) return "run";
    if (e.type === "checkbox") return "box:" + (e.closest("li")?.getAttribute("aria-label") ?? "plan");
    return e.getAttribute("aria-label") ?? e.dataset.testid ?? e.tagName;
  })()`);
/** 부드러운 스크롤이 끝날 때까지 기다린다. 시작이 늦을 수 있어 0.5초 동안 그대로여야 끝난 것으로 본다. */
const settled = () =>
  evaluate(`(async () => {
    const body = document.querySelector("${BODY}");
    for (let last = -1, same = 0, i = 0; i < 80 && same < 5; i++) {
      same = body.scrollTop === last ? same + 1 : 0;
      last = body.scrollTop;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
  })()`);
const setMotion = (value) => call("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value }] });
/** 초점이 있는 카드의 윗부분이 본문 안에 보이는지 */
const landed = () =>
  evaluate(`(() => {
    const body = document.querySelector("${BODY}").getBoundingClientRect();
    const card = document.activeElement.getBoundingClientRect();
    return card.top >= body.top - 1 && card.top < body.bottom - 24;
  })()`);
/** 마우스로 누른다. 라벨을 누를 때 브라우저가 옮기는 초점까지 확인하려면 스크립트의 `click()`으로는 모자라다. */
const tap = async (selector) => {
  // 스크롤하는 중에는 누르는 자리와 떼는 자리가 달라진다.
  await settled();
  const point = await evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    el.scrollIntoView({ block: "center" });
    const r = el.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  })()`);
  for (const type of ["mousePressed", "mouseReleased"]) await call("Input.dispatchMouseEvent", { type, ...point, button: "left", clickCount: 1 });
  await sleep(120);
  await settled();
};
const boxOf = (appId) => `#update-item-${appId} .ak-checks input`;
/** 창 안에서 따로 스크롤되는 영역의 수. 본문 하나만 있어야 한다. */
const scrollers = () =>
  evaluate(
    "[...document.querySelectorAll('dialog[open] *')].filter((e) => /auto|scroll/.test(getComputedStyle(e).overflowY) && e.scrollHeight > e.clientHeight + 1).length",
  );

/** 브라우저가 그리는 막대의 움직임은 스크립트로 읽을 수 없어, 그 자리의 그림이 달라지는지 본다. */
const barMoves = async () => {
  const { x, y, width, height } = await evaluate(
    "(() => { const { x, y, width, height } = [...document.querySelectorAll('progress:indeterminate')].at(-1).getBoundingClientRect(); return { x, y, width, height }; })()",
  );
  const pictures = new Set();
  for (let i = 0; i < 4; i++) {
    pictures.add((await call("Page.captureScreenshot", { format: "png", clip: { x, y, width, height, scale: 1 } })).data);
    await sleep(120);
  }
  return pictures.size > 1;
};

async function open(sample, lang, theme, [width, height], query = "") {
  await call("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  // 새 화면으로 바뀌기 전의 화면을 다 열린 것으로 잘못 보지 않게 표시해 둔다.
  await evaluate("window.previousPage = true");
  await call("Page.navigate", { url: `${origin}/?qaData=/sample-${sample}.json&lang=${lang}&theme=${theme}${query}` });
  // 창은 자료를 읽기 전에도 열려 있으므로, 업데이트 창은 내용이 채워질 때까지 기다린다.
  const ready = query.includes("qaState=loading")
    ? "main progress"
    : query.includes("view=discover")
      ? "[data-testid=discover-list]"
    : sample.startsWith("first")
      ? "main h2"
    : query.includes("qaUpdate")
      ? "body:has(.ak-workspace) dialog[open] [data-testid=update-body] > *"
      : /qaSettings|qaHistory|qaUninstall|qaRegister|openReview/.test(query)
        ? "body:has(.ak-workspace) dialog[open]"
        : ".ak-workspace";
  let opened = false;
  for (let i = 0; i < 300 && !opened; i++) {
    await sleep(50);
    opened = await evaluate(`!window.previousPage && document.readyState === "complete" && Boolean(document.querySelector("${ready}"))`);
  }
  if (!opened) throw new Error(`${sample}${query}: 화면이 15초 안에 열리지 않음`);
  await sleep(250);
}

async function capture(name) {
  (await evaluate(LAYOUT)).forEach((problem) => failures.push(`${name} ${problem}`));
  if (!outDir) return;
  // 캡처는 가끔 답이 오지 않는다. 화면의 상태는 바뀌지 않으므로 다시 찍는다.
  const shoot = () => call("Page.captureScreenshot", { format: "png" }, 5);
  const again = () => restoreWindow().then(shoot);
  const { data } = await shoot().catch(again).catch(again);
  fs.writeFileSync(path.join(outDir, `${name}.png`), Buffer.from(data, "base64"));
}

/** README에 넣는 화면 그림 */
async function takePreview(lang, size) {
  await open("preview", lang, "light", size, "&select=canvas-note");
  for (const id of ["canvas-note", "@example/build-tool", "example-linter"]) await click(`li:has([data-app-id="${id}"]) input[type=checkbox]`);
  await capture(lang === "ko" ? "preview" : `preview.${lang}`);
}

/** 목록과 업데이트 확인 창 */
async function checkConfirm(lang, theme, size) {
  const name = (scene) => `${prefix}-${lang}-${scene}-${size[0]}${theme === "dark" ? "-dark" : ""}`;
  const go = (sample, query) => open(sample, lang, theme, size, query);

  // 공식 릴리스가 아닌 빌드의 표시. 잘리거나 다른 글자와 겹치지 않아야 한다.
  for (const [scene, sample] of [["build-badge", "devbuild"], ["build-badge-empty", "firstdev"]]) {
    await go(sample);
    await capture(name(scene));
    const fits = await evaluate(`(() => {
      const badge = document.querySelector("[data-testid=build-badge]");
      const [box, before] = [badge, badge.previousElementSibling].map((e) => e?.getBoundingClientRect());
      const inside = box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight;
      return inside && badge.scrollWidth <= badge.clientWidth && (!before || before.right <= box.left);
    })()`);
    expect(name(scene), fits && (await text("[data-testid=build-badge]")) === "dev · 1a2b3c4", "개발 빌드 표시가 잘리거나 겹침");
  }
  // 저장소 이름이 긴 완료 알림이 떠도 표시가 밀려나지 않는다.
  await go("devbuild");
  await evaluate(`[...document.querySelectorAll(".ak-detail-pane button")].find((b) => b.innerText === ${JSON.stringify(TEXTS[lang]["action.link_repo"])}).click()`);
  await sleep(120);
  await type("#repo-input", "sample-organization-with-a-long-name/a-repository-with-a-very-long-descriptive-name-for-desktop-users");
  await answer({ link_repo: SAMPLES.devbuild });
  await click(RUN);
  await capture(name("build-badge-notice"));
  expect(name("build-badge-notice"), await evaluate(`(() => {
    const [notice, badge] = ["notice", "build-badge"].map((id) => document.querySelector("[data-testid=" + id + "]"));
    const [left, right] = [notice, badge].map((e) => e.getBoundingClientRect());
    const footer = badge.parentElement;
    return notice.innerText.includes("sample-organization") && left.right <= right.left && right.right <= footer.getBoundingClientRect().right && badge.scrollWidth <= badge.clientWidth && footer.scrollWidth <= footer.clientWidth;
  })()`), "긴 알림이 개발 빌드 표시를 밀어냄");

  await go("list");
  expect(name("list"), (await count("[data-testid=build-badge]")) === 0, "공식 릴리스에 개발 빌드 표시가 보임");
  await capture(name("list"));
  expect(name("list"), (await text("[data-testid=removes-first-excluded-note]")).includes("1"), "먼저 지우는 업데이트 제외 안내 없음");
  expect(name("list"), (await count("[data-testid=removes-first-badge]")) === 1 && (await count("[data-testid=manual-badge]")) === 2, "먼저 지우는 항목이나 직접 업데이트할 항목의 표시가 없음");
  const small = await evaluate(`[...document.querySelectorAll("button, select, summary, input:not([type=checkbox]), label:has(input[type=checkbox])")].filter((e) => { const r = e.getBoundingClientRect(); return r.width > 0 && (r.width < 24 || r.height < 24); }).map((e) => e.innerText || e.ariaLabel || e.className).join(" / ")`);
  expect(name("list"), !small, `누르는 자리가 24px보다 작음: ${small}`);
  expect(name("list"), await evaluate(seen("[data-testid=run-bar] .ak-run-btn")) && await evaluate("document.querySelector('[data-testid=run-bar] .ak-run-btn').disabled"), "고르기 전의 실행 막대가 없거나 누를 수 있음");
  // 화살표로 옮기면 초점도 그 행으로 가고, 창이 열려 있으면 뒤의 목록은 움직이지 않는다.
  await evaluate("document.querySelector('[data-app-id=notes]').focus()");
  await press("ArrowDown");
  expect(name("list"), await evaluate("document.activeElement.dataset.appId === 'snake3' && document.activeElement.dataset.active === 'true'"), "화살표로 옮긴 행에 초점이 없음");
  if (size[0] === 1280) {
    await click("[data-app-id=player]");
    expect(name("list"), await evaluate(seen("[data-testid=update-this]")), "상세에 이 프로그램만 업데이트하는 단추가 없음");
    await answer({ prepare_update_plan: { ...SAMPLES.fifty.qaPlan, items: SAMPLES.fifty.qaPlan.items.slice(0, 1) } });
    await click(".ak-row-check input");
    await click("[data-testid=update-this]");
    expect(name("list"), JSON.stringify((await sent("prepare_update_plan"))[0]?.appIds) === '["player"]' && (await count("dialog[open] [data-testid=review-item]")) === 1, "상세의 단추가 이 프로그램 하나로 확인 창을 열지 않음");
    expect(name("list"), (await count(".ak-row input:checked")) === 1, "상세의 단추가 왼쪽 선택을 바꿈");
    await press("ArrowDown");
    expect(name("list"), await evaluate("document.querySelector('.ak-row-btn[data-active=true]').dataset.appId === 'player'"), "창 뒤의 목록이 움직임");
    await go("list");
  }
  await click("[data-testid=select-all]");
  expect(name("list"), (await evaluate("document.querySelectorAll('.ak-row input:checked').length")) === 2, "모두 선택이 막힌 항목이나 먼저 지우는 업데이트를 고름");

  await go("list", "&select=shell");
  await capture(name("manual"));
  expect(name("manual"), await evaluate(seen("[data-testid=detail-block]")) && (await count("[data-testid=update-this]")) === 0, "직접 업데이트할 항목에 이유가 없거나 업데이트 단추가 있음");
  await go("list", "&query=sample%20game");
  await capture(name("search"));
  expect(name("search"), (await count("[data-app-id=game]")) === 1, "접힌 묶음에서 찾은 프로그램이 보이지 않음");

  await go("list", "&select=game");
  await evaluate("[...document.querySelectorAll('button[aria-expanded=false]')].at(-1)?.click()");
  await sleep(150);
  await capture(name("exe-current"));
  const row = await text('[data-app-id="game"] [data-col=version]');
  expect(name("exe-current"), row.includes("0.0.6.903") && !row.includes("0.0.6.212"), `최신인 항목이 업데이트처럼 표시됨: ${row}`);

  expect(name("exe-current"), !(await evaluate(`[...document.querySelectorAll(".ak-detail-pane button")].some((b) => [${LANGUAGES.map((l) => JSON.stringify(TEXTS[l]["action.skip"])).join()}].includes(b.innerText))`)), "최신인데 버전 건너뛰기가 있음");

  await go("list", "&select=player");
  if (size[0] === 560) {
    await evaluate("document.querySelector('.ak-detail-pane').scrollTop = 9000");
    expect(name("scope"), await evaluate(seen("[data-testid=detail-head] h2")) && await evaluate(seen(".ak-back-btn")), "아래로 내리면 프로그램 이름이나 목록 단추가 사라짐");
  }
  await click("[data-testid=install-scope] summary");
  await evaluate("document.querySelector('[data-testid=install-scope]').scrollIntoView({ block: 'center' })");
  await capture(name("scope"));
  expect(name("scope"), (await text("[data-testid=install-scope]")).includes("winget"), "설치 범위의 서로 다른 근거가 없음");
  expect(name("scope"), await evaluate(seen("[data-testid=privilege-banner] span")), "관리자 권한 안내가 보이지 않음");

  await go("list", "&qaState=loading");
  await capture(name("loading"));
  expect(name("loading"), await barMoves(), "불러오기 막대가 움직이지 않음");
  expect(name("loading"), await evaluate("[...document.querySelectorAll('header button, header input')].every((e) => e.disabled)"), "불러오는 동안 쓸 수 없는 단추가 켜져 있음");

  await go("first");
  await capture(name("first"));
  expect(name("first"), (await count("main button")) === 1 && (await count("main p")) === 2, "첫 화면에 설명이나 확인 단추가 없음");
  await evaluate("window.dispatchEvent(new Event('offline'))");
  await sleep(100);
  expect(name("first"), (await evaluate("document.body.innerText")).includes(TEXTS[lang]["banner.offline_first"]), "확인한 적이 없는데 마지막 확인 결과를 보여 준다고 안내함");
  await evaluate("window.dispatchEvent(new Event('online')); window.__TAURI_INTERNALS__ = { invoke: () => new Promise(() => {}) }");
  await click("main button");
  await capture(name("first-checking"));
  expect(name("first-checking"), (await text("main")).includes(TEXTS[lang]["list.first_checking"]) && (await count("main progress")) === 1, "처음 확인하는 동안 진행 표시가 없음");

  await go("limited");
  await capture(name("limited"));
  expect(name("limited"), await evaluate("[...document.querySelectorAll('[role=status] > svg, [role=alert] > svg')].every((icon) => Math.abs(icon.getBoundingClientRect().top - icon.nextElementSibling.getBoundingClientRect().top) < 8)"), "배너의 아이콘이 글과 다른 줄에 있음");
  const shown = await evaluate("document.body.innerText");
  expect(name("limited"), shown.includes("gh auth login") && shown.includes(SHARED[lang]["core.winget_not_installed"]), "요청 한도나 winget이 없을 때의 해결 방법이 없음");

  await go("earlier");
  await capture(name("earlier"));
  // 접힌 `최신` 묶음의 하나는 줄이 보이지 않는다.
  expect(name("earlier"), (await count("[data-testid=row-earlier]")) === 4, "이전 결과로 표시한 프로그램의 수가 다름");
  expect(name("earlier"), await evaluate(seen("[data-testid=earlier-banner] span")) && (await text("[data-testid=earlier-banner]")).includes("5"), "이전 결과를 보여 준다는 안내가 없음");
  await go("earlier", "&select=notes");
  await capture(name("earlier-detail"));
  expect(name("earlier-detail"), await evaluate(seen("[data-testid=earlier-result]")) && (await text("[data-testid=earlier-result]")).includes("2026"), "상세에 이전 결과를 확인한 시각이 없음");

  await go("fifty", "&qaUpdate=confirm");
  await capture(name("confirm50"));
  expect(name("confirm50"), await evaluate(seen("#update-start-reason button")), "실행할 수 없는 이유가 보이지 않음");
  expect(name("confirm50"), (await evaluate(`[...document.querySelectorAll("${BOXES}")].map((e) => e.closest("li")?.id).join()`)) === "update-item-app-13,update-item-app-31,update-item-app-45", "확인란이 해당 카드에 하나씩 있지 않음");
  expect(name("confirm50"), (await count("[data-testid=review-item]")) === 3 && (await count("[data-testid=ready-item]")) === 47, "확인할 것이 있는 프로그램만 펼치지 않음");
  expect(name("confirm50"), (await count("[data-testid=ready-item] dl")) === 0, "나머지 프로그램이 접혀 있지 않음");
  const fold = "[data-testid=ready-item] button[aria-expanded]";
  await evaluate(`document.querySelector("${fold}").focus()`);
  await press("Enter");
  expect(name("confirm50"), await evaluate(`(() => { const b = document.querySelector("${fold}"); return b === document.activeElement && b.ariaExpanded === "true" && document.getElementById(b.getAttribute("aria-controls"))?.querySelector("dl") !== null; })()`), "접힌 줄을 키보드로 펼칠 수 없음");
  await press("Enter");
  await evaluate(`document.querySelector("${fold}").scrollIntoView()`);
  await capture(name("confirm50-folded"));
  await click("#update-start-reason button");
  await settled();
  expect(name("confirm50"), (await focused()) === "Sample App 13" && await landed(), `아래 안내를 눌러도 첫 카드로 이동하지 않음: ${await focused()}`);
  expect(name("confirm50"), /(?=.*31)(?=.*50)/.test(await text("[data-testid=admin-count]")), "먼저 실행할 항목 수가 없음");
  await click(RUN);
  expect(name("confirm50"), (await focused()) === "Sample App 13" && (await checkedBoxes()) === "000", `꺼진 단추를 눌러도 첫 카드로 이동하지 않음: ${await focused()}`);
  await tap(boxOf("app-13"));
  expect(name("confirm50"), (await focused()) === "Sample App 31" && await landed(), `확인란을 고른 뒤 다음 카드로 가지 않음: ${await focused()}`);
  await capture(name("confirm50-moved"));
  await tap(boxOf("app-31"));
  expect(name("confirm50"), await evaluate(`document.querySelector("${RUN}").getAttribute("aria-disabled") === "true"`), "확인란이 남았는데 실행할 수 있음");
  await tap(boxOf("app-45"));
  expect(name("confirm50"), (await focused()) === "box:Sample App 45", `할 것이 없는데 초점을 옮김: ${await focused()}`);
  expect(name("confirm50"), await evaluate(`document.querySelector("${RUN}").getAttribute("aria-disabled") === "false"`), "확인란을 골라도 실행할 수 없음");
  const updates = await doubleClick(`document.querySelector("${RUN}")`);
  expect(name("confirm50"), updates === "execute_update_plan", `실행을 연속으로 누르면 여러 번 실행됨: ${updates}`);
  await go("fifty", "&qaUpdate=confirm");
  for (const id of ["app-13", "app-31", "app-45"]) await click(boxOf(id));
  await click(RUN);
  await capture(name("error"));
  expect(name("error"), await evaluate(seen("[data-testid=update-error] span span")), "실행 오류가 창 안에 보이지 않음");

  await go("checks", "&qaUpdate=confirm");
  await capture(name("checks6"));
  expect(name("checks6"), (await evaluate("document.querySelectorAll('[data-testid=start-checks] input').length")) === 6, "확인란이 6개가 아님");
  expect(name("checks6"), (await scrollers()) === 1, "창 안에 스크롤되는 영역이 하나가 아님");
  expect(name("checks6"), await evaluate(`[...document.querySelectorAll("${BOXES}")].every((e) => e.closest("[id$=-body] > .ak-checks:last-child"))`), "확인란이 카드의 맨 아래에 있지 않음");
  expect(name("checks6"), (await cardOrder()).startsWith("app-4,app-5,app-6,app-7,app-8,"), `확인할 프로그램이 맨 위에 있지 않음: ${await cardOrder()}`);
  expect(name("checks6"), /(?=[^]*43\.0 MB)(?=[^]*49)/.test(await text("[data-testid=download-estimate]")), "받을 크기와 알 수 없는 항목 수가 없음");
  expect(name("checks6"), /(?=[^]*D:)(?=[^]*Sample App 06)/.test(await text("[data-testid=disk-short]")), "여유 공간이 부족한 항목이 없음");
  expect(name("checks6"), await evaluate("document.querySelectorAll('[data-testid=scope-warning]').length === 1"), "설치 범위가 다른 파일의 경고 없음");
  expect(name("checks6"), (await count("[data-testid=item-scope] [data-warning]")) === 1, "두 범위에 설치된 항목의 안내 없음");

  const runDisabled = () => evaluate(`document.querySelector("${RUN}").getAttribute("aria-disabled") === "true"`);
  const heading = () => evaluate(`[...document.querySelectorAll("dialog[open] *")].filter((e) => e.childElementCount === 0 && e.textContent === ${JSON.stringify(TEXTS[lang]["update.extra_checks"])}).map((e) => e.tagName).join()`);

  // 누르는 자리가 움직이지 않게 바로 옮긴다. 부드러운 이동은 아래에서 따로 본다.
  await setMotion("reduce");
  await go("onecheck", "&qaUpdate=confirm");
  await capture(name("onecheck"));
  expect(name("onecheck"), (await heading()) === "H2" && (await count(BOXES)) === 1 && (await count("#update-item-notes-body > .ak-checks:last-child")) === 1, "제목이 한 번이 아니거나 확인란이 카드 아래에 없음");
  expect(name("onecheck"), await runDisabled(), "확인란을 고르지 않았는데 실행할 수 있음");
  const scrollTop = () => evaluate(`document.querySelector("${BODY}").scrollTop`);
  const whole = () =>
    evaluate(`(() => {
      const body = document.querySelector("${BODY}").getBoundingClientRect();
      const card = document.getElementById("update-item-notes").getBoundingClientRect();
      return card.top >= body.top && card.bottom <= body.bottom;
    })()`);
  const before = { top: await scrollTop(), whole: await whole() };
  await click("#update-start-reason button");
  await settled();
  expect(name("onecheck"), (await focused()) === "Sample Notes" && (await checkedBoxes()) === "0", `아래 안내를 누르면 확인란이 아니라 카드로 가야 함: ${await focused()}`);
  expect(name("onecheck"), before.whole ? (await scrollTop()) === before.top : await landed(), `다 보이는 카드를 스크롤하거나, 잘린 카드의 처음으로 가지 않음: ${before.whole}`);
  await tap(boxOf("notes"));
  await capture(name("onecheck-ticked"));
  expect(name("onecheck"), (await focused()) === "box:Sample Notes" && !(await runDisabled()), `한 항목을 고른 뒤 초점이 옮겨지거나 실행할 수 없음: ${await focused()}`);

  await go("severalchecks", "&qaUpdate=confirm");
  await capture(name("severalchecks"));
  const severity = await evaluate("[...document.querySelectorAll('#update-item-studio .ak-check')].map((e) => Number(e.dataset.severe !== undefined)).join('')");
  expect(name("severalchecks"), severity === "1100", `되돌리기 어려운 확인이 앞에 구분되어 있지 않음: ${severity}`);
  for (let i = 0; i < 4; i++) {
    expect(name("severalchecks"), await runDisabled(), `확인란 ${i}개만 골랐는데 실행할 수 있음`);
    await tap(`#update-item-studio .ak-check:nth-child(${i + 1}) input`);
    expect(name("severalchecks"), (await focused()) === "box:Sample Studio", `${i + 1}번째를 고른 뒤 초점이 옮겨짐: ${await focused()}`);
  }
  expect(name("severalchecks"), !(await runDisabled()), "모두 골라도 실행할 수 없음");

  await go("manychecks", "&qaUpdate=confirm");
  const order = "editor,paint,music,chat,recent,calm";
  expect(name("manychecks"), (await cardOrder()) === order && (await heading()) === "H2" && (await count("[data-testid=ready-item]")) === 1, `확인란, 경고, 나머지 순서가 아님: ${await cardOrder()}`);
  await evaluate(`document.querySelector("${BODY}").scrollTop = 0`);
  await capture(name("manychecks"));
  const left = async () => Number((await text("#update-start-reason")).match(/\d+/)?.[0] ?? 0);
  expect(name("manychecks"), (await left()) === 4, "남은 확인란을 프로그램마다 세지 않음");
  await tap(boxOf("editor"));
  await capture(name("manychecks-moved"));
  expect(name("manychecks"), (await checkedBoxes()) === "1000" && (await left()) === 3, `한 프로그램의 확인이 다른 프로그램에 적용됨: ${await checkedBoxes()}`);
  expect(name("manychecks"), (await focused()) === "Sample Paint" && await landed(), `다음 카드로 가지 않음: ${await focused()}`);
  // 옮겨 간 곳에서 Space를 다시 눌러도 선택되지 않는다.
  await press(" ");
  await settled();
  expect(name("manychecks"), (await checkedBoxes()) === "1000", "카드에 초점이 있는데 Space로 선택됨");
  await tap(boxOf("editor"));
  expect(name("manychecks"), (await focused()) === "box:Sample Editor" && (await checkedBoxes()) === "0000", `선택을 풀었는데 초점이 옮겨짐: ${await focused()}`);
  await evaluate(`document.querySelector("${boxOf("paint")}").focus()`);
  await press(" ");
  await settled();
  expect(name("manychecks"), (await checkedBoxes()) === "0100" && (await focused()) === "Sample Music", `키보드로 고른 뒤 다음 카드로 가지 않음: ${await focused()}`);
  await tap(boxOf("chat"));
  expect(name("manychecks"), (await focused()) === "Sample Editor" && await landed(), `뒤에 남은 것이 없을 때 앞의 카드로 가지 않음: ${await focused()}`);
  await tap(boxOf("editor"));
  await tap(boxOf("music"));
  expect(name("manychecks"), (await focused()) === "box:Sample Music" && !(await runDisabled()), `모두 고른 뒤 초점이 옮겨지거나 실행할 수 없음: ${await focused()}`);
  expect(name("manychecks"), (await cardOrder()) === order && (await scrollers()) === 1, "선택하는 동안 순서가 바뀌었거나 스크롤 영역이 둘 이상임");

  // 움직임 줄이기에서는 바로 옮기고, 아니면 부드럽게 옮긴다.
  for (const motion of ["reduce", "no-preference"]) {
    await setMotion(motion);
    await go("manychecks", "&qaUpdate=confirm");
    const jumped = await evaluate(`(() => {
      const body = document.querySelector("${BODY}");
      body.scrollTop = 0;
      document.querySelector("${boxOf("editor")}").click();
      return body.scrollTop > 0;
    })()`);
    expect(name("manychecks"), jumped === (motion === "reduce"), `prefers-reduced-motion: ${motion}인데 ${jumped ? "바로" : "부드럽게"} 옮김`);
    await settled();
    expect(name("manychecks"), (await focused()) === "Sample Paint" && await landed(), `${motion}에서 다음 카드가 보이지 않음`);
  }
  await setMotion("reduce");
  // 제외한 프로그램의 확인란은 사라지고 남은 선택은 해제된다.
  const without = { ...SAMPLES.manychecks.qaPlan, plan_id: "without-editor", items: SAMPLES.manychecks.qaPlan.items.filter((i) => i.app_id !== "editor") };
  await answer({ prepare_update_plan: { held: without } });
  await click(`#update-item-editor [aria-label=${JSON.stringify(TEXTS[lang]["update.exclude_label"].replace("{name}", "Sample Editor"))}]`);
  expect(name("manychecks"), await evaluate(`[...document.querySelectorAll("${BOXES}")].every((e) => e.disabled)`), "계획을 확인하는 동안 확인란을 누를 수 있음");
  await release();
  expect(name("manychecks"), (await checkedBoxes()) === "000" && (await count(boxOf("editor"))) === 0, `제외한 뒤의 확인란이 맞지 않음: ${await checkedBoxes()}`);

  await go("systemchanges", "&qaUpdate=confirm");
  await capture(name("systemchanges"));
  const PLAN_BOX = "[data-testid=check-group] [data-testid=also-changed] .ak-checks input";
  expect(name("systemchanges"), (await count(PLAN_BOX)) === 1 && (await count(BOXES)) === 2 && (await count("[data-testid=also-changed]")) === 1 && (await text("[data-testid=also-changed]")).includes("libsample1"), "함께 바뀌는 패키지의 목록과 확인란이 한 곳에 있지 않음");
  expect(name("systemchanges"), (await cardOrder()).startsWith("plan,sample-tool,") && (await text("[data-testid=also-changed]")).includes("Sample Editor") && (await count("[data-testid=review-group]")) === 0, `해당 프로그램의 이름이 없거나 경고 없는 프로그램이 경고 묶음에 있음: ${await cardOrder()}`);
  await tap(boxOf("sample-tool"));
  expect(name("systemchanges"), (await focused()) === "also-changed" && await landed() && await runDisabled(), `남은 계획 전체의 확인으로 가지 않음: ${await focused()}`);
  await tap(PLAN_BOX);
  await capture(name("systemchanges-ticked"));
  expect(name("systemchanges"), (await focused()) === "box:plan" && !(await runDisabled()), `모두 고른 뒤 초점이 옮겨지거나 실행할 수 없음: ${await focused()}`);
  // 함께 바뀌는 패키지의 동의는 그 카드에 이름이 있는 프로그램에만 보낸다.
  await answer({ execute_update_plan: { held: {} } });
  await click(RUN);
  const granted = Object.entries((await sent("execute_update_plan"))[0]?.consents ?? {}).filter(([, c]) => c.allow_system_changes).map(([id]) => id);
  expect(name("systemchanges"), granted.join() === "sample-editor", `함께 바뀌는 패키지의 동의를 보낸 곳: ${granted.join()}`);
  await call("Emulation.setEmulatedMedia", { features: [] });

  await go("risky", "&qaUpdate=confirm");
  await capture(name("risky"));
  expect(name("risky"), (await cardOrder()) === "snake3,studio,shell,unread", `업데이트 불가, 경고 순서가 아님: ${await cardOrder()}`);
  expect(name("risky"), (await evaluate("[...document.querySelectorAll('[data-testid=blocked-banner] .ak-link')].map((e) => e.innerText).join()")) === "Snake3 2025.12-1,Sample Studio,Sample Shell 7-x64", "배너와 카드의 순서가 다름");
  expect(name("risky"), (await text("#update-item-snake3")).includes("sample-agent.exe"), "실행 환경을 쓰는 프로그램의 이름 없음");
  expect(name("risky"), (await count(BOXES)) === 0, "업데이트할 수 없는 카드에 확인란이 있음");
  expect(name("risky"), await evaluate("document.querySelector('[data-testid=close-all]') === null"), "닫지 않는 프로그램에 닫기 안내가 있음");
  expect(name("risky"), (await count("[data-testid=item-blocked-badge]")) === 3 && (await count("#update-item-snake3 [data-testid=item-blocked-badge]")) === 1, "업데이트할 수 없는 항목의 표시가 없음");
  expect(name("risky"), /(?=[^]*Sample Studio)(?=[^]*Sample Shell)/.test(await text("[data-testid=blocked-banner]")), "제외할 항목의 이름이 없음");
  expect(name("risky"), (await count("[data-testid=admin-count]")) === 0, "지금 실행할 수 없는 항목을 방패 줄에서 셈");
  await click(RUN);
  expect(name("risky"), await evaluate("document.activeElement.dataset.testid === 'blocked-banner'"), "꺼진 단추를 눌러도 막힌 이유로 이동하지 않음");
  await evaluate(`document.querySelector("${BODY}").scrollTop = 9000`);
  await capture(name("risky-end"));

  await go("warnings", "&qaUpdate=confirm");
  await capture(name("warnings"));
  expect(name("warnings"), (await count("[data-testid=ready-item]")) === 4, "경고가 없는 항목만 접지 않음");
  await evaluate("document.querySelectorAll('[data-testid=ready-item] button[aria-expanded]').forEach((b) => b.click())");
  await sleep(150);
  // 카드에 새 경고를 더하고 판정에 빠뜨려도 잡도록, 표시뿐 아니라 경고에 쓰는 색도 본다.
  const hidden = await evaluate(`(() => {
    const probe = document.body.appendChild(document.createElement("i"));
    const colors = ["--a-check", "--a-recent"].map((name) => ((probe.style.color = "var(" + name + ")"), getComputedStyle(probe).color));
    probe.remove();
    return [...document.querySelectorAll("[data-testid=ready-item] *")].filter((e) => e.matches("[data-warning]") || colors.includes(getComputedStyle(e).color)).map((e) => e.textContent);
  })()`);
  expect(name("warnings"), hidden.length === 0, `접힌 줄에 경고가 숨어 있음: ${hidden.join(" / ")}`);
  // 드라이버와 덮어쓰기 방지 항목은 경고 대신 카드의 확인란이 사실을 적는다.
  const silent = await evaluate("[...document.querySelectorAll('[data-testid=review-item]')].filter((e) => !e.querySelector('[data-warning], .ak-checks')).map((e) => e.id).join()");
  expect(name("warnings"), silent === "update-item-high,update-item-disk", `펼친 카드에 경고가 없음: ${silent}`);
  expect(name("warnings"), (await count(boxOf("driver"))) === 1 && (await count(boxOf("protected"))) === 1, "카드 경고를 뺀 항목에 확인란이 없음");

  await go("mixed", "&qaUpdate=confirm");
  await capture(name("mixed"));
  const blockedText = await text("[data-testid=blocked-banner]");
  const banners = await evaluate("['continue-as-admin', 'blocked-banner', 'close-all'].map((id) => [...document.querySelectorAll(`[data-testid=${id}] .ak-link`)].map((e) => e.innerText).join()).join(' | ')");
  expect(name("mixed"), banners === "Sample Virtual Display Driver,Sample Subsystem | Sample Shell 7-x64,Sample Studio | ", `막힌 이유마다 이름을 한 번씩 적지 않음: ${banners}`);
  const narrow = await evaluate("[...document.querySelectorAll('dialog[open] .ak-banner-text')].map((e) => Math.round(e.getBoundingClientRect().width)).filter((width) => width < 300).join()");
  expect(name("mixed"), !narrow, `단추에 밀려 배너의 글이 좁은 기둥이 됨: ${narrow}px`);
  // 5개 가운데 2개는 관리자 권한이 필요하고 2개는 업데이트할 수 없으므로, 그 뒤에 할 수 있는 것은 1개이다.
  const rest = (key, n) => (TEXTS[lang][key][n === 1 ? "one" : "other"] ?? TEXTS[lang][key]).replace("{count}", n);
  expect(
    name("mixed"),
    (await text("[data-testid=continue-as-admin]")).includes(rest("update.admin_rest", 1)),
    `업데이트할 수 없는 항목까지 나머지로 셈: ${blockedText}`,
  );

  await go("asset", "&qaUpdate=confirm");
  await capture(name("asset"));
  const [first, second] = SAMPLES.asset.qaPlan.items[0].asset_candidates.map((c) => c.name);
  const picked = { ...SAMPLES.asset.qaPlan, plan_id: "picked", items: SAMPLES.asset.qaPlan.items.map((i) => ({ ...i, needs_asset_selection: false })) };
  expect(name("asset"), (await evaluate("document.querySelector('dialog[open] select').value")) === "" && (await text("dialog[open]")).includes(second), "정해지지 않은 파일이 골라진 것처럼 보임");
  await click("#update-start-reason button");
  expect(name("asset"), await evaluate("document.activeElement.tagName === 'SELECT'"), "아래 안내를 눌러도 파일 고르는 칸으로 이동하지 않음");
  await answer({ prepare_update_plan: picked });
  await evaluate(`(() => { const s = document.querySelector("dialog[open] select"); Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(s, ${JSON.stringify(first)}); s.dispatchEvent(new Event("change", { bubbles: true })); })()`);
  await sleep(150);
  expect(name("asset"), (await sent("prepare_update_plan"))[0]?.assetOverrides.tool === first, "첫 번째 파일을 골라도 앱에 알리지 않음");
  expect(name("asset"), await evaluate(`document.querySelector("${RUN}").getAttribute("aria-disabled") === "false" && document.querySelector("dialog[open] select").value === ${JSON.stringify(first)}`), "첫 번째 파일을 골라도 실행할 수 없음");
  await capture(name("asset-picked"));

  // 일반 닫기 한 번, 모두 닫기 한 번을 거쳐 실행하고, 닫은 프로그램을 결과에서 다시 연다.
  const ready = (ids) => ({ ...SAMPLES.closable.qaPlan, plan_id: `closed-${ids.length}`, items: SAMPLES.closable.qaPlan.items.map((i) => ({ ...i, running_processes: ids.includes(i.app_id) ? [] : i.running_processes })) });
  const closed = { app_id: "editor", closed: true, reopen: true, phase: "waiting", remaining: [], close_block: null };
  await go("closable", "&qaUpdate=confirm");
  await capture(name("closable"));
  await answer({ close_running_app: closed, prepare_update_plan: ready(["editor"]) });
  await click("#update-item-editor dd button");
  await sleep(150);
  expect(name("closable"), (await sent("close_running_app")).length === 1 && !(await text("[data-testid=close-all]")).includes("Sample Editor"), "하나만 닫을 수 없음");
  await go("closable", "&qaUpdate=confirm");
  await answer({
    close_running_app: closed,
    prepare_update_plan: ready(["editor", "paint"]),
    // Windows의 실행 확인에서 취소해도 닫은 프로그램을 다시 열 수 있어야 한다.
    execute_update_plan: {
      snapshot: SAMPLES.closable.snapshot,
      summary: SAMPLES.closable.summary,
      run: {
        ...SAMPLES.closable.qaRun,
        results: SAMPLES.closable.qaRun.results.map((r) =>
          r.app_id === "editor" ? { ...r, outcome: "user_cancelled", reason_i18n: { code: "result_prompt_cancelled", params: {} }, verified_version: null } : r),
      },
    },
  });
  await click("[data-testid=close-all] .ak-btn");
  await sleep(150);
  expect(name("closable"), (await sent("close_running_app")).map((a) => a.appId).join() === "editor,paint", "모두 닫기가 두 프로그램에 닫기를 요청하지 않음");
  await click(RUN);
  await sleep(200);
  await capture(name("closable-result"));
  expect(name("closable-result"), (await text("[data-testid=closed-apps]")).includes("Sample Editor"), "닫은 프로그램을 모아 알리지 않음");

  await go("admin", "&qaUpdate=confirm");
  await capture(name("needs-admin"));
  expect(name("needs-admin"), await evaluate(seen("[data-testid=continue-as-admin] .ak-btn")), "관리자 권한으로 이어서 하는 단추가 보이지 않음");
  const continued = await doubleClick("document.querySelector('[data-testid=continue-as-admin] .ak-btn')");
  expect(name("needs-admin"), continued.startsWith("prepare_admin_plan"), `관리자 권한 계획을 만들지 않음: ${continued}`);
  await go("elevated", "&qaUpdate=confirm");
  await capture(name("elevated"));
  expect(name("elevated"), (await evaluate("document.querySelectorAll('[data-testid=start-checks] input').length")) === 2, "드라이버, 바뀐 파일 확인란만 있지 않음");
  expect(name("elevated"), (await text("[data-testid=modified-portable]")).includes("2026.12.20") && (await text("[data-testid=locale-change]")).includes("en-US"), "바뀐 파일의 버전이나 바뀔 언어가 없음");
  expect(name("elevated"), (await text("[data-testid=item-services]")).includes("Sample VM Service"), "멈출 서비스의 이름 없음");
  expect(name("elevated"), (await count(boxOf("driver"))) === 1 && (await count("[data-testid=continue-as-admin]")) === 0, "드라이버 확인란이 없거나 관리자 권한 단추가 다시 나옴");
  await evaluate("document.querySelectorAll('[data-testid=start-checks] input').forEach((box) => box.click())");
  const elevated = await doubleClick(`document.querySelector("${RUN}")`);
  expect(name("elevated"), elevated === "execute_admin_plan", `관리자 권한 계획을 다른 명령으로 실행함: ${elevated}`);

  // 모든 항목이 관리자 권한을 기다리면 관리자 권한 계획을 바로 확인받는다.
  const runList = async () => {
    await click("[data-testid=select-all]");
    await click("[data-testid=run-bar] .ak-run-btn");
    await sleep(200);
  };
  const plural = (key, n) => (TEXTS[lang][key][n === 1 ? "one" : "other"] ?? TEXTS[lang][key]).replace("{count}", n);
  // 다른 패키지도 바꿔야 해서 실패한 `.deb`는 다시 할 때 그 카드에서 확인받고, 창을 닫았다가 열면 그 상태가 남지 않는다.
  await go("debretry", "&qaUpdate=result");
  await answer({ prepare_update_plan: SAMPLES.debretry.qaPlan });
  await click("[data-testid=retry-failed] button");
  await sleep(200);
  await capture(name("deb-retry"));
  expect(name("deb-retry"), (await count(boxOf("deb"))) === 1, "다시 할 때 `.deb` 카드에 확인란이 없음");
  await evaluate("document.querySelector('dialog[open]').close()");
  await sleep(200);
  await runList();
  expect(name("deb-reopen"), (await count("dialog[open] [data-testid=review-item], dialog[open] [data-testid=ready-item]")) === 1 && (await count(BOXES)) === 0, "창을 다시 열었는데 앞 실행의 확인란이 남음");

  await go("single", "");
  await answer({ prepare_update_plan: SAMPLES.single.qaNormalPlan, prepare_admin_plan: SAMPLES.single.qaPlan, execute_admin_plan: { error: { code: "sample_rejected" } } });
  await runList();
  await capture(name("single-admin"));
  expect(name("single-admin"), (await sent("prepare_admin_plan")).length === 1 && (await count("[data-testid=continue-as-admin], [data-testid=high-impact-count], [data-testid=admin-count], [data-testid=start-checks]")) === 0, "한 항목의 확인 창에 관리자 권한 단계, 요약 줄, 확인란이 남음");
  expect(name("single-admin"), (await text(RUN)) === plural("update.start_as_admin", 1), "첫 확인의 단추가 관리자 권한으로 시작하지 않음");
  await click(RUN);
  const ran = (await sent("execute_admin_plan"))[0];
  const given = ran?.consents[SAMPLES.single.qaPlan.items[0].app_id];
  expect(name("single-admin"), ran?.planId === "plan-admin" && given.allow_recent && given.allow_stop_services && !given.allow_locale_change, `카드에 적은 확인을 보내지 않음: ${JSON.stringify(ran)}`);

  // 일반 권한 항목을 제외하면 바로 관리자 권한 계획이 되고, 되돌리면 일반 권한 계획으로 돌아온다.
  const [driver, subsystem, notes] = SAMPLES.admin.qaPlan.items;
  const onlyAdmin = { ...SAMPLES.elevated.qaPlan, plan_id: "admin-only", items: SAMPLES.elevated.qaPlan.items.slice(0, 1) };
  const labelled = (key, item) => `[aria-label=${JSON.stringify(TEXTS[lang][key].replace("{name}", item.app_name))}]`;
  await go("list", "");
  await answer({ prepare_update_plan: SAMPLES.admin.qaPlan });
  await runList();
  expect(name("admin-switch"), (await count("[data-testid=continue-as-admin]")) === 1 && (await sent("prepare_admin_plan")).length === 0, "섞인 목록에서 두 단계를 유지하지 않음");
  await answer({ prepare_update_plan: { ...SAMPLES.admin.qaPlan, plan_id: "rest", items: [driver, subsystem] }, prepare_admin_plan: onlyAdmin });
  await click(labelled("update.exclude_label", notes));
  await sleep(200);
  expect(name("admin-switch"), (await sent("prepare_admin_plan")).length === 1 && (await count("[data-testid=continue-as-admin]")) === 0, "남은 항목이 모두 관리자 권한인데 두 단계임");
  await answer({ prepare_update_plan: SAMPLES.admin.qaPlan, prepare_admin_plan: onlyAdmin });
  await click(labelled("update.include_label", notes));
  await sleep(200);
  expect(name("admin-switch"), (await sent("prepare_admin_plan")).length === 0 && (await count("[data-testid=continue-as-admin]")) === 1, "되돌린 일반 권한 항목을 관리자 권한 계획에 넣음");

  // 다시 확인하지 못하면 목록과 계획을 모두 그대로 둔다.
  const failed = { error: { code: "sample_rejected" } };
  await answer({ prepare_update_plan: failed });
  await click(labelled("update.exclude_label", notes));
  await sleep(200);
  expect(name("recheck-failed"), (await count(labelled("update.include_label", notes))) === 0 && (await count(labelled("update.exclude_label", notes))) === 1 && (await count("[data-testid=update-error]")) === 1, "다시 확인하지 못한 제외가 목록에만 반영됨");
  await answer({ prepare_update_plan: { ...SAMPLES.admin.qaPlan, plan_id: "rest", items: [driver, subsystem] }, prepare_admin_plan: onlyAdmin });
  await click(labelled("update.exclude_label", notes));
  await sleep(200);
  await answer({ prepare_update_plan: failed });
  await click(labelled("update.include_label", notes));
  await sleep(200);
  expect(name("recheck-failed"), (await count(labelled("update.include_label", notes))) === 1, "다시 확인하지 못한 되돌리기로 항목이 목록과 계획에서 모두 사라짐");
  await click("[data-testid=start-checks] input");
  await click(RUN);
  expect(name("recheck-failed"), (await sent("execute_admin_plan"))[0]?.planId === onlyAdmin.plan_id, "화면의 목록과 다른 계획을 실행함");

  // 접힌 묶음: 업데이트 출처 없음, 다운로드 파일, 다운로드 압축 파일
  await go("groups", "&expandGroup=untracked&qaReceived=1&qaShowArchives=1");
  await evaluate("document.querySelector('[data-app-id=setup]').scrollIntoView()");
  await capture(name("groups"));
  const listed = await evaluate("document.body.innerText");
  expect(name("groups"), (await count("[data-app-id=viewer]")) === 1 && listed.includes(SHARED[lang]["status.untracked"] ?? TEXTS[lang]["status.untracked"]) && listed.includes(SAMPLES.groups.snapshot.download_archives[0].file_name), "접힌 묶음의 항목이 보이지 않음");
  await go("groups", "&select=editor");
  await evaluate("document.querySelector('.ak-detail-pane details summary')?.scrollIntoView({ block: 'center' })");
  await capture(name("security-quiet"));
  expect(name("security-quiet"), (await text(".ak-detail-pane")).includes(TEXTS[lang]["security.no_information.no_data"]) && !(await text(".ak-detail-pane")).includes(TEXTS[lang]["security.no_information_title"]), "보안 자료가 없다는 안내가 한 줄이 아님");
  const waitReason = (days) => [TEXTS[lang]["detail.release_date_reason"]].map((t) => (typeof t === "string" ? t : t.other).replace("{count}", days))[0];
  expect(name("security-quiet"), !(await text(".ak-detail-pane")).includes(waitReason(3)), "최신인 항목에 대기 기간을 확인하지 못했다고 안내함");
  await go("nowait", "&select=notes");
  await capture(name("nowait"));
  expect(name("nowait"), !(await text(".ak-detail-pane")).includes(waitReason(0)), "대기 기간이 0일인데 확인하지 못했다고 안내함");
  await go("groups", "&tab=unknown_origin&expandExcluded=1");
  await evaluate("[...document.querySelectorAll('details > summary')].at(-1).click()");
  await sleep(120);
  await capture(name("unknown-origin"));
  const unknown = await evaluate("document.body.innerText");
  expect(name("unknown-origin"), unknown.includes(TEXTS[lang]["unknown_origin.hide"]) && unknown.includes(TEXTS[lang]["unknown_origin.show_again"]) && unknown.includes("Sample Hidden Tool"), "숨기기 단추나 숨긴 목록이 없음");

  await go("closing", "&qaUpdate=confirm");
  await capture(name("closing"));
  const all = await text("[data-testid=close-all]");
  expect(name("closing"), all.includes("Sample Editor") && all.includes("Sample Paint") && !all.includes("Sample Board"), "한꺼번에 닫을 이름이 맞지 않음");
  expect(name("closing"), await evaluate("document.activeElement?.closest('li')?.innerText.includes('Sample Reader') && document.activeElement.previousElementSibling !== null"), "강제 종료 확인에서 취소에 초점이 없음");
  await evaluate("document.activeElement.scrollIntoView({ block: 'center' })");
  await capture(name("closing-force"));
}

/** 진행 · 결과와 나머지 창 */
async function checkRest(lang, theme, size) {
  const name = (scene) => `${prefix}-${lang}-${scene}-${size[0]}${theme === "dark" ? "-dark" : ""}`;
  const go = (sample, query) => open(sample, lang, theme, size, query);

  await go("admin", "&qaUpdate=result");
  await capture(name("result-admin"));
  expect(name("result-admin"), await evaluate(seen("[data-testid=continue-as-admin] .ak-btn")), "결과에 관리자 권한으로 이어서 하는 단추가 없음");
  expect(name("result-admin"), !(await text("[data-testid=retry-failed]")), "관리자 권한이 필요한 항목을 그대로 다시 하게 함");
  expect(name("result-admin"), (await evaluate("['failed', 'admin_required'].map((kind) => document.querySelector(`[data-kind=${kind}]`).innerText.match(/\\d+/)[0]).join()")) === "0,1", "시작하지 않은 항목을 실패로 셈");
  expect(name("result-admin"), (await count("[data-testid=problem-actions]")) === 0, "시작하지 않은 항목에 문제 정보 단추가 있음");
  await go("elevated", "&qaUpdate=result");
  await capture(name("result-service"));
  expect(name("result-service"), (await text("[data-testid=service-warning]")).includes("SampleVMService"), "다시 켜지 못한 서비스 안내 없음");
  expect(name("result-service"), (await text("[data-testid=service-warning] code")) === "sc start SampleVMService" && (await count("[data-kind=service_check]")) === 1 && (await count("[data-testid=service-label]")) === 1, "서비스를 켜는 명령이나 확인 필요 표시가 없음");
  expect(name("result-service"), (await count("[data-testid=problem-actions]")) === 1, "서비스를 켜지 못했는데 문제 정보 단추가 없음");
  expect(name("result-service"), (await scrollers()) <= 1, "창 안에 스크롤되는 영역이 둘 이상임");
  await click("[data-testid=leftover-files] .ak-link");
  expect(name("result-service"), (await count("[data-testid=leftover-files] li")) === 12, "남은 파일을 모두 볼 수 없음");
  const leftover = await text("[data-testid=leftover-files]");
  expect(name("result-service"), leftover.includes("12") && leftover.includes("plugins/old-codec-1.dll"), "새 버전에서 없어진 파일의 개수나 이름이 없음");

  await go("checks", "&qaUpdate=running");
  await capture(name("running-download"));
  expect(name("running-download"), /(?=[^]*59\.1 MB)(?=[^]*329\.1 MB)(?=[^]*270\.0 MB)/.test(await text("[data-testid=run-bytes]")), "전체에서 받은 크기와 남은 크기가 없음");
  const stop = "[data-testid=stop-after]";
  const FOOT = "dialog[open] .ak-foot-actions button";
  expect(name("running"), (await count(FOOT)) === 2, "내려받는 중에 멈추는 방법 두 가지가 없음");
  const before = await text(stop);
  await click(stop);
  await capture(name("running-stopping"));
  expect(name("running"), await evaluate(seen("[data-testid=update-stopping]")), "멈출 예정이라는 표시가 없음");
  await click(stop);
  expect(name("running"), (await text(stop)) === before && !(await text("[data-testid=update-stopping]")), "멈추기를 되돌릴 수 없음");
  // 취소를 누른 뒤에는 멈추기와 계속 진행을 고를 수 없다.
  await click(stop);
  await click(FOOT);
  await capture(name("running-cancelling"));
  expect(name("running-cancelling"), (await count(FOOT)) === 1 && await evaluate(`document.querySelector("${FOOT}").disabled`), "취소하는 중에 다른 단추를 누를 수 있음");
  expect(name("running-cancelling"), await evaluate(seen("[data-testid=update-cancelling]")), "취소하는 중이라는 표시가 없음");
  expect(name("running-cancelling"), !(await text("[data-testid=update-stopping]")), "취소와 멈추기 표시가 함께 보임");
  await go("refreshing", "&qaUpdate=running");
  await capture(name("running-refresh"));
  expect(name("running-refresh"), (await count(FOOT)) === 0, "목록을 갱신하는 중에 멈추기를 누를 수 있음");
  expect(name("running-refresh"), !(await text("[data-testid=current-item]")).includes("Sample App"), "목록을 갱신하는 중에 끝난 프로그램의 이름이 남음");
  await go("fifty", "&qaUpdate=running");
  await capture(name("running-admin"));
  expect(name("running-admin"), await barMoves(), "대기 막대가 움직이지 않음");
  expect(name("running-admin"), (await count(FOOT)) === 1, "취소할 수 없는 단계에 다운로드 취소가 있음");
  await go("prompt", "&qaUpdate=running");
  await capture(name("running-prompt"));
  expect(name("running-prompt"), (await text("[data-testid=current-item]")).includes("Windows") && await evaluate(seen("[data-testid=update-waiting]")), "Windows의 확인 창을 찾아보라는 안내가 없음");
  expect(name("running-prompt"), (await count("dialog[open] [role=status] [role=status]")) === 0 && await evaluate("Boolean(document.querySelector('[data-testid=update-waiting]').closest('[role=status]')?.querySelector('[data-testid=current-item]'))"), "진행 중인 항목과 안내를 화면 읽기 프로그램이 따로 알림");
  await go("risky", "&qaUpdate=running");
  await capture(name("running-leftover"));
  expect(name("running-leftover"), (await count(stop)) === 0, "마지막 항목인데 멈추기를 누를 수 있음");

  await go("risky", "&qaUpdate=result");
  await capture(name("result-removed"));
  expect(name("result-removed"), await evaluate(seen("[data-testid=removed-banner] strong")), "삭제된 프로그램 안내가 보이지 않음");
  expect(name("result-removed"), (await text("dialog[open]")).includes("winget install --id Example.Snake3"), "다시 설치하는 명령 없음");
  // 좁으면 화면에서는 줄을 바꾸지만 복사하는 값은 한 줄이다.
  const reinstall = "winget install --id Example.Snake3 --exact --scope machine";
  const shownAndCopied = await evaluate(`(async () => {
    const copied = [];
    navigator.clipboard.writeText = async (value) => copied.push(value);
    const code = document.querySelector("dialog[open] code");
    code.parentElement.querySelector("button").click();
    await new Promise((resolve) => setTimeout(resolve, 50));
    getSelection().selectAllChildren(code);
    const selected = getSelection().toString();
    getSelection().removeAllRanges();
    return [code.textContent, selected, ...copied];
  })()`);
  expect(name("result-removed"), JSON.stringify(shownAndCopied) === JSON.stringify([reinstall, reinstall, reinstall]), `명령이나 복사한 값이 한 줄 그대로가 아님: ${JSON.stringify(shownAndCopied)}`);
  expect(name("result-removed"), /(?=.*3)(?=.*1)(?=.*2)/.test(await text("[data-testid=retry-failed] .ak-banner-text")), "다시 할 수 없는 삭제된 항목의 수가 없음");
  await answer({ open_app_folder: null });
  await click("#update-result-snake3 .ak-btn");
  expect(name("result-removed"), JSON.stringify(await sent("open_app_folder")) === '[{"appId":"snake3","leftover":true}]', "남은 폴더를 열 수 없음");
  await evaluate(`document.querySelector("${BODY}").scrollTop = 9000`);
  await capture(name("result-end"));
  expect(name("result-end"), await evaluate("document.querySelector('[data-testid=retry-failed] button') !== null"), "실패한 항목만 다시 하는 단추가 없음");
  await go("checks", "&qaUpdate=result");
  await capture(name("result-stopped"));
  expect(name("result-stopped"), /(?=[^]*3)(?=[^]*Sample Music)/.test(await text("[data-testid=not-run]")), "실행하지 않은 항목이 없음");

  await go("cancelled", "&qaUpdate=result");
  await capture(name("result-cancelled"));
  const cancelled = await text(BODY);
  expect(name("result-cancelled"), ["core.result_prompt_cancelled", "core.result_version_not_confirmed", "core.next_check_version_manually"].every((key) => cancelled.includes(SHARED[lang][key])), `취소한 업데이트의 결과 문장이 없음: ${cancelled}`);

  await go("reboot", "&qaUpdate=result");
  await capture(name("result-reboot"));
  expect(name("result-reboot"), (await text("[data-testid=reboot-banner]")).includes("Sample Notes"), "다시 시작해야 한다는 안내가 없음");

  // 되돌리는 동안과 되돌린 뒤의 상태를 결과 창 안에 보여 준다.
  await go("undoable", "&qaUpdate=result");
  await capture(name("result-undoable"));
  await evaluate(`window.__TAURI_INTERNALS__ = {
    invoke: (command) => command === "rollback_app" ? new Promise((resolve) => (window.finishRollback = resolve)) : Promise.resolve({ entries: [], backups_by_app: {} }),
  }`);
  await click("#update-result-notes .ak-btn");
  expect(name("result-rollback"), (await text("#update-result-notes [data-testid=result-label]")) === SHARED[lang]["outcome.rolling_back"] && (await count("#update-result-notes .ak-btn")) === 0, "되돌리는 중이라는 표시가 결과 창에 없음");
  await evaluate(`fetch("/sample-undoable.json").then((r) => r.json()).then(({ snapshot, summary }) => window.finishRollback({ snapshot, summary, backup: {} }))`);
  await sleep(300);
  await capture(name("result-rollback"));
  expect(name("result-rollback"), (await text("#update-result-notes")).includes(SHARED[lang]["outcome.rolled_back"]) && !(await text("#update-result-notes")).includes("1.5.0"), "되돌린 결과가 결과 창에 없거나 업데이트의 결과가 남음");
  expect(name("result-rollback"), (await count("[data-testid=result-summary] [data-kind=rolled_back]")) === 1, "되돌린 항목을 요약에서 따로 세지 않음");

  // 저장소를 공개하기 전에는 제보하기 단추가 없어야 한다.
  const problemButtons = "document.querySelector('[data-testid=problem-actions]')?.querySelectorAll('button').length";
  await go("risky", "&qaUpdate=result");
  expect(name("result-problem"), (await evaluate(problemButtons)) === 2, "공개 전 문제 정보 단추가 두 개가 아님");
  await go("reportable", "&qaUpdate=result");
  expect(name("result-problem"), (await evaluate(problemButtons)) === 3, "공개한 뒤에도 제보하기 단추가 없음");

  await go("interrupted", "");
  await capture(name("interrupted"));
  expect(name("interrupted"), await evaluate(seen("[data-testid=interrupted-banner] span")), "끝나지 않은 작업 안내가 보이지 않음");
  await click("[data-testid=interrupted-banner] .ak-btn");
  expect(name("interrupted"), await evaluate("document.querySelector('[data-app-id=player]').dataset.active === 'true'"), "끝나지 않은 프로그램으로 이동하지 않음");
  await click("button[data-testid=open-settings]");
  await click("dialog[open] [data-testid=open-diagnostics]");
  await capture(name("diagnostics"));
  expect(name("diagnostics"), await evaluate(seen("[data-testid=diagnostics-files] td")), "들어갈 파일이 보이지 않음");
  expect(name("diagnostics"), (await count("dialog[open]")) === 1, "진단 창 뒤에 설정 창이 남아 있음");
  expect(name("diagnostics"), (await text("[data-testid=diagnostics-redacted]")).includes("37"), "가린 곳의 수가 없음");
  const sentErrors = await evaluate(`(async () => {
    const sent = [];
    window.__TAURI_INTERNALS__ = { invoke: async (command, args) => (sent.push([command, args]), "C:\\\\Diagnostics\\\\pcrab.zip") };
    [...document.querySelectorAll("dialog[open]")].at(-1).querySelector(".ak-run-btn").click();
    setTimeout(() => { throw new TypeError("sample uncaught"); });
    Promise.reject({ code: "sample_rejected" });
    await new Promise((resolve) => setTimeout(resolve, 200));
    delete window.__TAURI_INTERNALS__;
    return sent.map(([command, args]) => [command, args?.kind, args?.message].join(" ").trim());
  })()`);
  expect(
    name("ui-errors"),
    ["save_diagnostics", "report_ui_error error TypeError: sample uncaught", 'report_ui_error rejection {"code":"sample_rejected"}'].every((line) => sentErrors.includes(line)),
    `처리되지 않은 오류를 로그로 넘기지 않음: ${sentErrors.join(" / ")}`,
  );
  expect(name("diagnostics-saved"), await evaluate(seen("[data-testid=diagnostics-save-again]")), "저장한 뒤 다른 위치에 저장하는 단추가 보이지 않음");
  await capture(name("diagnostics-saved"));
  const opened = await doubleClick(`document.querySelector("${RUN}")`);
  expect(name("diagnostics-saved"), opened.startsWith("open_diagnostics_folder"), `저장한 뒤의 주 단추가 폴더를 열지 않음: ${opened}`);
  const saves = await doubleClick("document.querySelector('[data-testid=diagnostics-save-again]')");
  expect(name("diagnostics-saved"), saves === "save_diagnostics", `저장을 연속으로 누르면 저장 창이 여러 번 열림: ${saves}`);

  // 고친 설정은 진단 창을 다녀와도 남아 있고, 오류는 창 안에 나온다.
  await go("folders", "&qaSettings=1");
  await capture(name("settings"));
  expect(name("settings"), await evaluate(seen(RUN)) && (await scrollers()) <= 1, "저장 단추가 창 밖으로 밀림");
  await type("#min-age-input", "7");
  await click("dialog[open] [data-testid=open-diagnostics]");
  await click("dialog[open] .ak-btn");
  expect(name("settings"), (await evaluate("document.querySelector('dialog[open] #min-age-input')?.value")) === "7" && (await evaluate("document.activeElement.dataset.testid")) === "open-diagnostics", "진단 창을 닫으면 고친 설정이나 초점이 사라짐");
  await answer({ update_settings: { error: { code: "settings_save_failed_sample" } } });
  await click(RUN);
  expect(name("settings"), await evaluate(seen("[data-testid=settings-error] span span")) && (await count("main [role=alert], header ~ div [role=alert]")) === 0, "설정을 저장하지 못한 이유가 창 안에만 나오지 않음");
  await click("dialog[open] .ak-dialog-foot .ak-btn");
  expect(name("settings"), (await count("dialog[open]")) === 0 && (await count("header ~ div [role=alert]")) === 0, "창을 닫은 뒤에 오류가 남음");

  // 백업: 큰 것부터 보여 주고, 확인받은 백업만 지운다.
  const backupTitle = "[data-testid=backup-settings] h2";
  const showBackups = () => evaluate("document.querySelector('[data-testid=backup-settings]').scrollIntoView()");
  expect(name("backups-none"), (await go("folders", "&qaSettings=1"), await text(backupTitle)).endsWith("0 MB") && (await count("[data-testid=backup-list]")) === 0, "백업이 없을 때 크기가 0이 아니거나 목록이 있음");
  await go("backups", "&qaSettings=1");
  await showBackups();
  await capture(name("backups"));
  expect(name("backups"), (await text(backupTitle)).endsWith("2.4 GB") && (await text("[data-testid=backup-list] li")).includes("Sample Subtitle Editor 4.0.10"), "전체 용량이나 가장 큰 백업이 맞지 않음");
  expect(name("backups"), Boolean(await text("[data-testid=backups-over-limit]")) && (await scrollers()) <= 1 && (await evaluate("(({ scrollHeight, clientHeight }) => scrollHeight <= clientHeight + 1)(document.querySelector('dialog[open]'))")), "한도를 넘은 안내가 없거나 스크롤이 둘 이상임");
  await click("[data-testid=backup-list] li button");
  await capture(name("backups-ask"));
  expect(name("backups-ask"), (await text("[data-testid=backup-ask]")).includes("Sample Subtitle Editor 4.0.10") && Boolean(await text("[data-testid=backup-last]")) && await evaluate(seen("[data-testid=backup-ask-yes]")), "마지막 백업이라는 안내나 확인 버튼이 보이지 않음");
  await click("[data-testid=backup-ask] .ak-btn:not([data-testid])");
  expect(name("backups-ask"), (await count("[data-testid=backup-ask]")) === 0 && (await count("[data-testid=backup-list] li")) === 5, "취소해도 확인이 남거나 목록이 바뀜");
  await evaluate("[...document.querySelectorAll('[data-testid=backup-list] input')].slice(1, 3).forEach((e) => e.click())");
  await click("[data-testid=backup-delete-selected]");
  const { qaBackups } = SAMPLES.backups;
  const left = qaBackups.backups.filter((b) => !["bk-2", "bk-3"].includes(b.backup_id));
  await answer({ remove_backups: { removed: [], failed: [] }, list_backups: { ...qaBackups, backups: left }, load_update_history: { entries: [], backups_by_app: {} } });
  await click("[data-testid=backup-ask-yes]");
  await sleep(150);
  expect(name("backups-removed"), JSON.stringify(await sent("remove_backups")) === '[{"backupIds":["bk-2","bk-3"]}]' && !(await text("[data-testid=backup-list]")).includes("Sample Notes") && (await count("[data-testid=backup-ask]")) === 0, "고른 백업만 지우지 않거나 목록이 그대로임");

  await go("backups", "&qaSettings=1");
  await type("#backup-count-input", "1");
  await answer({ preview_backup_limits: [qaBackups.backups[2]], remove_backups: { removed: [], failed: [] }, list_backups: qaBackups, load_update_history: { entries: [], backups_by_app: {} }, update_settings: { error: { code: "settings_save_failed_sample" } } });
  await click(RUN);
  await capture(name("backups-limit"));
  expect(name("backups-limit"), (await text("[data-testid=backup-ask]")).includes("Sample Notes 1.3.0") && await evaluate(seen("[data-testid=backup-ask-yes]")) && (await sent("update_settings")).length + (await sent("remove_backups")).length === 0, "한도를 줄일 때 지울 백업을 보여 주고 확인받지 않음");
  await click("[data-testid=backup-ask-yes]");
  await sleep(150);
  expect(name("backups-limit"), JSON.stringify(await sent("remove_backups")) === '[{"backupIds":["bk-3"]}]' && (await sent("update_settings"))[0]?.backupMaxCount === 1, "확인한 뒤 지우고 저장하지 않음");

  await go("backups", "&qaSettings=1");
  await click("#keep-backups-input");
  await showBackups();
  await capture(name("backups-off"));
  expect(name("backups-off"), Boolean(await text("[data-testid=backups-off]")) && (await count("#backup-count-input")) === 0, "백업을 보관하지 않는데 한도가 남아 있음");
  await answer({ update_settings: { error: { code: "settings_save_failed_sample" } }, list_backups: qaBackups });
  await click(RUN);
  expect(name("backups-off"), (await sent("update_settings"))[0]?.keepBackups === false && (await sent("preview_backup_limits")).length === 0, "보관하지 않는 설정을 저장하지 않음");

  // 숫자는 치는 대로 들어가고, 칸을 벗어날 때 범위에 맞춘다.
  const typed = (selector) => evaluate(`document.querySelector("${selector}").value`);
  const retype = async (selector, keys) => {
    await evaluate(`(() => { const e = document.querySelector("${selector}"); e.focus(); e.select(); })()`);
    for (const key of keys) await press(key);
  };
  await go("backups", "&qaSettings=1");
  await retype("#backup-mb-input", "512");
  await retype("#backup-count-input", "5");
  expect(name("backups-typing"), [await typed("#backup-mb-input"), await typed("#backup-count-input")].join() === "512,5", `한도에 친 숫자가 그대로 들어가지 않음: ${await typed("#backup-mb-input")}, ${await typed("#backup-count-input")}`);
  await retype("#backup-mb-input", ["7", "Tab"]);
  await retype("#backup-count-input", ["9", "9", "Tab"]);
  await retype("#min-age-input", ["9", "9", "9", "Tab"]);
  expect(name("backups-typing"), [await typed("#backup-mb-input"), await typed("#backup-count-input"), await typed("#min-age-input")].join() === "64,20,90", "칸을 벗어나도 범위에 맞추지 않음");

  // 지우거나 저장하는 동안에는 바꾸거나 닫거나 다시 누를 수 없다.
  const CLOSE = "dialog[open] .ak-dialog-foot .ak-btn";
  const locked = () => evaluate(`["#language-select", "#min-age-input", "#keep-backups-input", "#backup-mb-input", "${CLOSE}", "${RUN}"].every((s) => document.querySelector(s).matches(":disabled"))`);
  const pressEscape = async () => {
    await press("Escape");
    await press("Escape");
    await evaluate(`document.querySelector("${CLOSE}")?.click()`);
  };
  const history = { entries: [], backups_by_app: {} };
  const twins = [
    ...["2026-12-22T03:00:00Z", "2026-12-22T09:30:00Z"].map((created_at, i) => ({ ...qaBackups.backups[1], backup_id: `twin-${i}`, created_at })),
    ...["2026-12-01T03:00:00Z", "2026-12-02T03:00:00Z"].map((created_at, i) => ({ ...qaBackups.backups[5], backup_id: `half-${i}`, created_at })),
  ];
  await go("backups", "&qaSettings=1");
  await answer({ remove_backups: { held: { removed: [], failed: [] } }, list_backups: { ...qaBackups, backups: twins }, load_update_history: history });
  await click("[data-testid=backup-list] li button");
  await click("[data-testid=backup-ask-yes]");
  const lockedWhileRemoving = await locked();
  await pressEscape();
  expect(name("backups-locked"), lockedWhileRemoving && (await count("dialog[open]")) === 1, "백업을 지우는 동안 설정을 바꾸거나 닫을 수 있음");
  await release();
  expect(name("backups-locked"), !(await locked()) && (await count("[data-testid=backup-list] li")) === twins.length, "지운 뒤에도 잠겨 있거나 목록이 그대로임");
  const spoken = await evaluate("[...document.querySelectorAll('[data-testid=backup-list] [aria-label]')].map((e) => e.ariaLabel)");
  expect(name("backups-names"), new Set(spoken).size === twins.length * 2, `읽어 주는 이름이 같은 백업이 있음: ${spoken.join(" / ")}`);

  // 같은 백업을 다시 물어도 확인으로 옮기고, 대상과 마지막 백업이라는 안내까지 읽어 준다.
  const asked = "document.activeElement.contains(document.querySelector('[data-testid=backup-ask]')) && document.activeElement !== document.body";
  await click("[data-testid=backup-list] li button");
  await evaluate("document.querySelector('#language-select').focus()");
  await click("[data-testid=backup-list] li button");
  const described = await evaluate("document.getElementById(document.activeElement.getAttribute('aria-describedby'))?.innerText ?? ''");
  expect(name("backups-asked-again"), (await evaluate(asked)) && (await evaluate(seen("[data-testid=backup-ask-yes]"))) && described.includes("Sample Notes 1.4.0"), "같은 백업을 다시 물을 때 확인으로 옮기지 않거나 대상을 읽어 주지 않음");
  await answer({ remove_backups: { removed: [], failed: [] }, list_backups: { error: { code: "core_sample_unreadable" } }, load_update_history: history });
  await click("[data-testid=backup-ask-yes]");
  await sleep(200);
  await showBackups();
  await capture(name("backups-unreadable"));
  expect(name("backups-unreadable"), !(await text(backupTitle)).includes(TEXTS[lang]["common.checking"] ?? SHARED[lang]["common.checking"]) && (await text("[data-testid=backups-error]")).includes("core_sample_unreadable"), "목록을 읽지 못했는데 확인 중으로 남거나 이유가 없음");
  // 화면 읽기 프로그램은 미리 있던 자리에 글이 들어올 때만 읽는다.
  const status = "document.querySelector('#keep-backups-input').closest('div').querySelector('[role=status]')";
  await evaluate(`void (window.statusBefore = ${status})`);
  await click("#keep-backups-input");
  expect(name("backups-off-spoken"), await evaluate(`Boolean(window.statusBefore?.innerText) && window.statusBefore === ${status}`), "보관을 껐을 때의 안내를 읽어 주지 않음");

  // 지워질 백업을 확인하는 동안 두 번 누르거나 닫아도 한 번만 저장한다.
  await go("backups", "&qaSettings=1");
  await type("#backup-count-input", "10");
  await answer({ preview_backup_limits: { held: [] }, update_settings: { error: { code: "settings_save_failed_sample" } }, list_backups: qaBackups });
  await evaluate(`(() => { const b = document.querySelector("${RUN}"); b.click(); b.click(); })()`);
  await sleep(120);
  const lockedWhileAsking = await locked();
  await pressEscape();
  expect(name("backups-save-once"), lockedWhileAsking && (await count("dialog[open]")) === 1, "저장하는 동안 설정을 바꾸거나 닫을 수 있음");
  await release();
  expect(name("backups-save-once"), (await sent("preview_backup_limits")).length === 1 && (await sent("update_settings")).length === 1, "두 번 누르면 두 번 저장함");
  // 지워질 백업을 알 수 없으면 저장하지 않는다.
  await go("backups", "&qaSettings=1");
  await type("#backup-count-input", "1");
  await answer({ preview_backup_limits: { error: { code: "core_sample_unreadable" } }, update_settings: { error: { code: "settings_save_failed_sample" } }, list_backups: qaBackups });
  await click(RUN);
  await sleep(150);
  expect(name("backups-preview-failed"), (await sent("update_settings")).length === 0 && (await text("[data-testid=settings-error]")).includes("core_sample_unreadable"), "지워질 백업을 확인하지 못했는데 저장하거나 이유를 알리지 않음");

  await go("backups", "&qaUpdate=confirm");
  await capture(name("backup-estimate"));
  expect(name("backup-estimate"), (await text("[data-testid=backup-estimate]")).includes("2.3 GB"), "만들 백업의 예상 크기가 없음");
  await go("unkept", "&qaUpdate=confirm");
  await evaluate("document.querySelector('[data-testid=ready-item] button[aria-expanded=false]')?.click()");
  await sleep(120);
  await capture(name("backup-unkept"));
  expect(name("backup-unkept"), (await text("dialog[open]")).includes(TEXTS[lang]["update.rollback_off"]), "백업을 보관하지 않아 되돌릴 수 없다는 표시가 없음");
  expect(name("backup-unkept"), (await count("[data-testid=backup-estimate]")) === 0, "백업을 보관하지 않는데 백업 크기를 알림");

  await go("nobackups", "&qaHistory=1");
  await capture(name("history-nobackups"));
  expect(name("history-nobackups"), (await text("dialog[open]")).includes("Sample Notes") && (await count("[data-testid=history-rollback]")) === 0, "백업이 없는 기록에 되돌리기 버튼이 있음");
  await go("nobackups", "&select=notes");
  expect(name("detail-nobackups"), !(await text(".ak-detail-pane")).includes(TEXTS[lang]["action.rollback_previous"]), "백업이 없는 프로그램의 상세에 되돌리기 버튼이 있음");

  await go("ownversion", "&select=flute");
  await capture(name("own-version"));
  expect(name("own-version"), (await text("[data-testid=own-version]")).includes("1.2") && (await text("[data-testid=detail-version]")).includes("1.3") && !(await text("[data-testid=detail-version]")).includes("1.2"), "설치한 릴리스 버전이 아니거나 프로그램에 적힌 버전이 없음");
  await go("ownversion", "&qaUpdate=result");
  await capture(name("own-version-result"));
  expect(name("own-version-result"), (await text("#update-result-flute")).includes("1.2"), "결과에 프로그램에 적힌 버전이 없음");

  await go("list");
  await evaluate(`[...document.querySelectorAll(".ak-detail-pane button")].find((b) => b.innerText === ${JSON.stringify(TEXTS[lang]["action.link_repo"])}).click()`);
  await sleep(120);
  await type("#repo-input", "sample-org/notes");
  await answer({ link_repo: { error: { code: "link_failed_sample" } } });
  await click(RUN);
  await capture(name("link-error"));
  expect(name("link-error"), await evaluate(seen("[data-testid=link-error] span span")), "연결하지 못한 이유가 창 안에 보이지 않음");

  await go("review", "&openReview=1");
  await capture(name("review"));
  expect(name("review"), (await count("dialog[open] input[type=radio]")) === 2 && (await count("dialog[open] input[type=checkbox]")) === 1, "후보가 여럿인 프로그램에서 하나만 고르게 하지 않음");
  await click("dialog[open] input[type=radio]");
  expect(name("review"), (await count("dialog[open] input:checked")) === 1, "후보를 고를 수 없음");
  await click("dialog[open] input[type=radio]");
  expect(name("review"), (await count("dialog[open] input:checked")) === 0, "고른 후보를 다시 눌러 해제할 수 없음");

  await go("list", "&qaHistory=1");
  await capture(name("history"));
  expect(name("history"), (await text("dialog[open] code")).startsWith("winget install") && (await count("dialog[open] [data-testid=problem-actions]")) === 1, "기록에 명령 복사나 문제 정보 단추가 없음");
  await click("[data-testid=history-rollback]");
  await sleep(150);
  await capture(name("history-error"));
  expect(name("history-error"), await evaluate(seen("[data-testid=history-error] span")), "되돌리기 오류가 기록 창 안에 보이지 않음");

  await go("list", "&qaHistory=1");
  const rollbacks = await doubleClick("[...document.querySelectorAll('[data-testid=history-rollback]')].at(-1)");
  expect(name("history"), rollbacks === "rollback_app", `되돌리기를 연속으로 누르면 여러 번 실행됨: ${rollbacks}`);
  await go("removable", "&select=player&qaUninstall=1");
  const uninstalls = await doubleClick("[...document.querySelectorAll('dialog[open] button')].at(-1)");
  expect(name("uninstall"), uninstalls === "execute_uninstall", `삭제를 연속으로 누르면 여러 번 실행됨: ${uninstalls}`);

  await go("list", "&select=player&qaUninstall=1");
  await capture(name("uninstall-running"));
}

/** 실사용 의견으로 더한 상태와, 확인 창에서 뒤로 미뤘던 다듬기 */
async function checkFeedback(lang, theme, size) {
  const name = (scene) => `${prefix}-${lang}-${scene}-${size[0]}${theme === "dark" ? "-dark" : ""}`;
  const go = (sample, query) => open(sample, lang, theme, size, query);
  const t = (key, params = {}) => Object.entries(params).reduce((s, [k, v]) => s.replace(`{${k}}`, v), TEXTS[lang][key] ?? SHARED[lang][key]);
  const FOOT = "dialog[open] .ak-foot-actions button";
  const foot = () => evaluate(`[...document.querySelectorAll("${FOOT}")].map((e) => e.innerText.trim()).join("|")`);
  const controls = `${t("update.cancel_download")}|${t("update.stop_after")}`;

  await go("slow", "&qaUpdate=running");
  await capture(name("running-slow"));
  const slow = await text("[data-testid=slow-download]");
  expect(name("running-slow"), slow.includes("45") && slow.includes(t("update.slow_hint")), `느린 다운로드 안내나 다른 방식의 권장이 없음: ${slow}`);
  expect(name("running-slow"), !(await text("[data-testid=current-item]")).includes("45"), "지연 문장이 두 번 보임");
  expect(name("running-slow"), (await count("[data-testid=update-waiting]")) === 0, "내려받는 중에 관리자 확인 안내가 보임");
  expect(name("running-slow"), await barMoves(), "전체 크기를 모르는데 막대가 비율을 그림");
  expect(name("running-slow"), (await text("[data-testid=item-bytes]")) === t("update.item_bytes_unknown", { done: "1.2 MB" }), "이번 항목에서 받은 크기가 없음");
  const atLeast = await text("[data-testid=run-bytes]");
  expect(name("running-slow"), atLeast.includes(t("update.run_bytes_at_least", { done: "59.1 MB", total: "329.1 MB" })) && atLeast.includes(t("update.run_excluded", { tools: "npm" })), `전체 크기의 최솟값이나 빠진 도구가 없음: ${atLeast}`);
  expect(name("running-slow"), (await foot()) === controls, `winget 다운로드를 취소할 수 없음: ${await foot()}`);
  await answer({ cancel_update_run: null });
  await click(FOOT);
  expect(name("running-slow"), (await sent("cancel_update_run")).length === 1, "취소 요청을 보내지 않음");

  await go("slownohint", "&qaUpdate=running");
  await capture(name("running-slow-nohint"));
  expect(name("running-slow-nohint"), !(await text("[data-testid=slow-download]")).includes("wininet"), "권할 것이 없는데 다른 방식을 권함");
  expect(name("running-slow-nohint"), (await evaluate("document.querySelectorAll('dialog[open] progress:indeterminate').length")) === 0, "크기를 아는데 막대가 비율을 그리지 않음");
  expect(name("running-slow-nohint"), (await text("[data-testid=item-bytes]")) === t("update.item_bytes", { done: "1.2 MB", total: "43.0 MB", left: "41.8 MB" }), await text("[data-testid=item-bytes]"));

  await go("preparing", "&qaUpdate=running");
  await capture(name("running-prepare"));
  expect(name("running-prepare"), (await text("[data-testid=current-item]")).includes(SHARED[lang]["stage.prepare"]) && (await foot()) === t("update.stop_after"), "준비 단계의 이름이 없거나, 받기 전인데 다운로드 취소 단추가 보임");
  expect(name("running-prepare"), !(await text("dialog[open]")).includes(t("update.not_cancellable")), "적용을 시작하기 전인데 적용 중이라고 적음");
  await go("fifty", "&qaUpdate=running");
  expect(name("running-apply"), (await text("dialog[open]")).includes(t("update.not_cancellable")), "적용 중인데 취소할 수 없다는 표시가 없음");

  await go("feedback", "&qaUpdate=result");
  await capture(name("result-feedback"));
  const retry = await text("[data-testid=retry-failed]");
  expect(name("result-feedback"), retry.includes(t("update.failed_title_partly", { total: 4, count: 3 })), `백신이 막은 항목을 다시 할 항목에서 빼지 않음: ${retry}`);
  expect(name("result-feedback"), (await count("[data-testid=blocking-service]")) === 1 && (await text("#update-result-desktop")).includes(t("update.blocking_service", { service: "Sample VM Service" })), "결과 문장에 없는 서비스 이름을 적지 않음");
  expect(name("result-feedback"), (await count("[data-testid=remove-previous]")) === 1 && (await count("dialog[open]")) === 1, "이전 버전 삭제 단추가 없거나 저절로 삭제 창이 열림");
  await click("[data-testid=remove-previous]");
  await sleep(200);
  await capture(name("result-remove-previous"));
  expect(name("result-remove-previous"), (await count("dialog[open]")) === 2, "이전 버전의 삭제 창이 열리지 않음");
  expect(name("result-remove-previous"), await evaluate("document.body.innerText.includes('C:\\\\Sample\\\\notes\\\\uninstall.exe')"), "삭제 창이 다른 프로그램의 제거 명령을 보임");

  await go("restarters", "&qaUpdate=confirm");
  await capture(name("restarters"));
  const service = await text("#update-item-assistant");
  expect(name("restarters"), service.includes(t("close.service", { service: "Sample VM Service" })) && !service.includes(SHARED[lang]["close_block.service"]), `서비스 안내가 없거나 두 번 보임: ${service}`);
  expect(name("restarters"), (await text("#update-item-desktop [data-testid=close-parent]")).includes("Sample Desktop"), "먼저 닫을 프로그램을 알리지 않음");

  // 좁은 화면에서는 줄을 눌러야 상세가 열린다.
  const detail = async (id) => {
    await go("health", `&select=${id}`);
    if (size[0] < 700) await click(`[data-app-id="${id}"]`);
  };
  await go("health", "");
  await capture(name("health-list"));
  expect(name("health-list"), (await count("[data-testid=missing-files-badge]")) === 1, "파일이 없는 항목만 목록에 표시하지 않음");
  // 설치된 버전과 새 버전이 같으면 화살표 없이 한 번만 적는다.
  const sameRow = await text('[data-app-id="same"] [data-col=version]');
  expect(name("health-same"), sameRow === "2.0", `목록이 같은 버전을 두 번 적음: ${sameRow}`);
  await detail("same");
  const sameDetail = await text("[data-testid=detail-version]");
  expect(name("health-same"), sameDetail.includes("2.0") && !sameDetail.includes("→"), `상세가 같은 버전을 화살표로 이음: ${sameDetail}`);
  await detail("broken");
  await capture(name("health-missing"));
  expect(name("health-missing"), (await count("[data-testid=detail-missing-files]")) === 1 && (await evaluate(`Boolean(document.querySelector('.ak-detail-pane section[aria-label=${JSON.stringify(t("uninstall.section"))}]')?.nextElementSibling)`)), "파일 없음 표시나 위쪽의 삭제 단추가 없음");
  await detail("old");
  expect(name("health-old"), (await count("[data-testid=detail-missing-files]")) === 0, "일부 파일만 없는 항목을 파일 없음으로 표시함");
  await capture(name("health-superseded"));
  await click("[data-testid=open-newer]");
  expect(name("health-superseded"), (await text(".ak-detail-pane h2")) === "Sample New", "새 버전 항목으로 이동하지 않음");
  const section = () => `document.querySelector('.ak-detail-pane section[aria-label=${JSON.stringify(t("winget.title"))}]')`;
  const wingetButtons = () => evaluate(`[...${section()}.querySelectorAll("button[data-testid^=winget-]")].map((e) => e.innerText.trim()).join("|")`);
  for (const [id, labels, packageId] of [["unlinked", ["winget.restore", "winget.find"], "Example.unlinked"], ["notes", ["winget.unlink"], null]]) {
    await detail(id);
    await evaluate(`${section()}.scrollIntoView({ block: "center" })`);
    await capture(name(`winget-${id}`));
    expect(name(`winget-${id}`), (await wingetButtons()) === labels.map((key) => t(key)).join("|"), `winget 단추가 다름: ${await wingetButtons()}`);
    // 짧은 ID는 가운데에서 나누지 않고 통째로 다음 줄로 보낸다.
    expect(name(`winget-${id}`), await evaluate(`${section()}.querySelector("strong").getBoundingClientRect().height < 24`), "패키지 ID가 두 줄로 나뉨");
    await answer({ set_winget_id: { error: { code: "core_sample_unreadable" } } });
    await click(`.ak-detail-pane [data-testid=winget-pin]`);
    const [args] = await sent("set_winget_id");
    expect(name(`winget-${id}`), args?.appId === id && args?.packageId === packageId, `보낸 값이 다름: ${JSON.stringify(args)}`);
  }
  await detail("unlinked");
  await answer({ find_winget_candidates: { error: { code: "core_sample_unreadable" } } });
  await click(`.ak-detail-pane [data-testid=winget-find]`);
  expect(name("winget-unlinked"), (await sent("find_winget_candidates"))[0]?.appId === "unlinked", "연결을 끊은 프로그램의 후보를 찾지 않음");

  // 배너의 제외 단추는 무엇을 빼는지에 따라 이름이 다르다.
  for (const sample of ["mixed", "warnings"]) {
    await go(sample, "&qaUpdate=confirm");
    const labels = await evaluate("[...document.querySelectorAll('dialog[open] .ak-banner-actions button')].map((e) => e.innerText.trim())");
    expect(name(`${sample}-exclude`), labels.length > 1 && new Set(labels).size === labels.length, `배너의 단추 이름이 겹침: ${labels}`);
  }
  // 기존 버전을 먼저 지운다는 말은 카드에 한 번만 적는다. 막힌 카드에는 확인란이 없어 "기존 버전 처리" 줄에 남는다.
  const statements = async (card) => {
    const body = await text(card);
    return [SHARED[lang]["core.risk_removes_first"], SHARED[lang]["upgrade_behavior.uninstall_previous"], t("update.check.allow_uninstall_previous")].map((s) => Number(body.includes(s))).join("");
  };
  await go("severalchecks", "&qaUpdate=confirm");
  expect(name("removal-once"), (await statements("#update-item-studio")) === "001", await statements("#update-item-studio"));
  await go("risky", "&qaUpdate=confirm");
  expect(name("removal-once-blocked"), (await statements("#update-item-snake3")) === "010", await statements("#update-item-snake3"));

  // 실행 오류는 단추 곁에 두어 본문의 윗줄을 밀거나 가리지 않는다.
  await go("severalchecks", "&qaUpdate=confirm");
  for (const box of await evaluate(`[...document.querySelectorAll("${BOXES}")].map((_, i) => i)`)) await evaluate(`document.querySelectorAll("${BOXES}")[${box}].click()`);
  await click(RUN);
  await capture(name("error-position"));
  const placed = await evaluate(`(() => { const e = document.querySelector("[data-testid=update-error]")?.getBoundingClientRect(); const b = document.querySelector("${BODY}").getBoundingClientRect(); return e ? e.top >= b.bottom - 1 : false; })()`);
  expect(name("error-position"), placed, "오류 알림이 본문 위에 있음");
}

/** 0.2.0에서 더한 화면: 목록 정렬, 설정 기록, GitHub 링크 설치, 자체 업데이트, 주기적 확인, 설치 실패 이유 */
async function checkAdded(lang, theme, size) {
  const name = (scene) => `${prefix}-${lang}-${scene}-${size[0]}${theme === "dark" ? "-dark" : ""}`;
  const go = (sample, query) => open(sample, lang, theme, size, query);
  const t = (key, params = {}) => Object.entries(params).reduce((s, [k, v]) => s.replaceAll(`{${k}}`, v), TEXTS[lang][key] ?? SHARED[lang][key]);
  const shot = async (scene, condition, detail = "") => {
    await capture(name(scene));
    expect(name(scene), condition, detail);
  };
  /** 화면을 여는 동안 저절로 보내는 조회 */
  const quiet = {
    get_app_icons: {},
    list_backups: { total_bytes: 0, keep_backups: true, max_count: 3, max_mb: 1024, over_limit: false, backups: [] },
    estimate_backup_sizes: {},
    preview_uninstall: { error: { code: "core_sample_unreadable" } },
    load_update_history: { entries: [], backups_by_app: {} },
  };
  const mock = (answers = {}) => answer({ ...quiet, ...answers });
  const choose = async (selector, value) => {
    await evaluate(`(() => { const e = document.querySelector(${JSON.stringify(selector)}); Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), "value").set.call(e, ${JSON.stringify(value)}); e.dispatchEvent(new Event(e.tagName === "SELECT" ? "change" : "input", { bubbles: true })); })()`);
    await sleep(150);
  };
  const disabled = (selector) => evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)})?.disabled)`);
  const reveal = (selector) => evaluate(`document.querySelector(${JSON.stringify(selector)})?.scrollIntoView({ block: "nearest" })`);
  const consents = () => evaluate(`[...document.querySelectorAll("dialog[open] input[data-consent]")].map((e) => e.dataset.consent + ":" + Number(e.checked)).join()`);
  const tick = (kind) => click(`dialog[open] input[data-consent=${kind}]`);
  const rows = () => evaluate("[...document.querySelectorAll('.ak-row[data-app-id], [data-app-id].ak-row, [data-app-id]')].map((e) => e.dataset.appId)");

  // 목록 정렬
  await go("stage2", "");
  await shot("added-list", (await count("[data-testid=open-install]")) === 0 && (await count("[data-testid=sort]")) === 1, "설치된 프로그램 화면에 링크로 설치하는 단추가 있거나 정렬 선택이 없음");
  const sameLine = (a, b) =>
    evaluate(`(() => { const [a, b] = ${JSON.stringify([a, b])}.map((s) => document.querySelector(s).getBoundingClientRect()); return Math.abs(a.top + a.height / 2 - b.top - b.height / 2) < 3; })()`);
  expect(name("added-list"), await sameLine(".ak-search", "[data-testid=open-settings]"), "설정 단추가 검색 칸과 다른 줄에 있음");
  // 목록 칸이 좁으면 필터만으로 한 줄이 찬다.
  if (await evaluate("document.querySelector('.ak-list-pane').clientWidth > 640")) expect(name("added-list"), await sameLine(".ak-impact-filter", ".ak-sort"), "정렬만 다음 줄로 밀림");
  await choose("[data-testid=sort]", "name");
  const names = await rows();
  await shot("sort-name", names.length === 10 && names.indexOf("canvas") === 0, `이름순이 아님: ${names}`);
  await choose("[data-testid=sort]", "date");
  const dated = await rows();
  await shot("sort-date", dated.slice(0, 3).join() === "fresh,canvas,patchcrab", `날짜순이 아님: ${dated}`);
  const dates = await evaluate("[...document.querySelectorAll('.ak-row-btn .ak-col-age')].filter((e) => e.checkVisibility() && /2026|—/.test(e.innerText)).length");
  expect(name("sort-date"), dates === dated.length, `날짜가 보이지 않는 행이 있음: ${dates}/${dated.length}`);
  await choose("#patchcrab-search", "Canvas");
  expect(name("sort-search"), (await rows()).join() === "canvas", `정렬한 목록에서 검색이 되지 않음: ${await rows()}`);
  await choose("#patchcrab-search", "");
  await choose("[data-testid=sort]", "status");

  // 상세의 설치 기록
  const detail = async (id) => {
    await go("stage2", `&select=${id}`);
    if (size[0] < 700) await click(`[data-app-id="${id}"]`);
  };
  await go("stage2", "");
  for (const id of ["notes", "snake3", "player", "notes"]) await click(`[data-app-id="${id}"]`);
  expect(name("detail-switch"), (await count("[data-testid=setup]")) === 1, `다른 프로그램을 고르면 설정 기록 영역이 겹쳐 쌓임: ${await count("[data-testid=setup]")}`);
  await detail("same");
  const sameDetail = await text("[data-testid=detail-version]");
  expect(name("version-same"), sameDetail.includes("2.0") && !sameDetail.includes("→"), `2.0과 v2.0을 화살표로 이음: ${sameDetail}`);
  await detail("canvas");
  await reveal("[data-testid=found-location]");
  await shot("detail-found", (await text("[data-testid=found-location]")).includes("canvas-note"), "찾은 설치 위치가 없음");
  await click("[data-testid=setup-installed] summary");
  await reveal("[data-testid=setup-add]");
  await shot("detail-setup", (await count("[data-testid=setup-step]")) === 2 && (await text("[data-testid=setup-reason]")).includes("Diagrams"), "설치 이유나 설정 기록이 없음");
  await mock({ record_setup_step: STAGE2.inventory, remove_setup_step: STAGE2.inventory, set_install_reason: { error: { code: "error_io", params: { detail: "Access is denied. (os error 5)" } } } });
  await click("[data-testid=setup-add]");
  await choose("[data-testid=setup-text]", "PATH += D:\\Tools\\canvas");
  await reveal("[data-testid=setup-save]");
  await shot("detail-step-form", !(await disabled("[data-testid=setup-save]")), "기록을 저장할 수 없음");
  await click("[data-testid=setup-save]");
  const [recorded] = await sent("record_setup_step");
  expect(name("detail-step-form"), recorded?.appId === "canvas" && recorded.step.kind === "config", `보낸 값이 다름: ${JSON.stringify(recorded)}`);
  await click("[data-testid=setup-remove]");
  expect(name("detail-remove"), (await sent("remove_setup_step")).length === 0 && (await text("[data-testid=setup-remove]")) === t("setup.remove_confirm"), "한 번 눌러 바로 지움");
  await click("[data-testid=setup-remove]");
  expect(name("detail-remove"), (await sent("remove_setup_step"))[0]?.stepId === "s1", "두 번째에 지우지 않음");
  await click("[data-testid=setup-reason-edit]");
  await click("[data-testid=setup-reason-save]");
  await reveal("[data-testid=setup-error]");
  await shot("detail-reason-error", (await count("[data-testid=setup-error]")) === 1 && (await count("form:has([data-testid=setup-reason-input]) [data-testid=setup-error]")) === 1, "저장 오류가 입력 칸 바로 아래에 없거나 입력이 닫힘");

  // GitHub 링크로 설치
  const flow = (execute, extra = {}) =>
    mock({ open_catalog: VERSIONED.catalog, inspect_repo: STAGE2.inspection, prepare_install_plan: STAGE2.installPlan, execute_install_plan: execute, cancel_update_run: true, ...extra });
  const payload = (result) => ({ result, ...STAGE2.inventory });
  const toFindings = async () => {
    await choose("[data-testid=install-repo]", "example-labs/canvas-note");
    await click("[data-testid=install-check]");
    await sleep(120);
  };
  const toPlan = async () => {
    await click("[data-testid=install-review]");
    await sleep(120);
  };

  await go("stage2running", "");
  await flow({ held: payload(STAGE2.install.confirm) });
  await openInstall();
  await shot("install-empty", await disabled("[data-testid=install-check]"), "주소 없이 확인할 수 있음");
  await toFindings();
  await shot("install-findings", (await text("[data-testid=finding-release]")).includes("v1.4.0") && (await count("[data-testid=installed-match]")) === 1 && (await count("[data-testid=cautions]")) === 1, "확인한 결과가 빠짐");
  await reveal("[data-testid=install-reason]");
  await choose("[data-testid=install-reason]", "Diagrams for meeting notes");
  await shot("install-options", (await count("[data-testid=install-folder]")) === 1 && (await count("[data-testid=install-asset]")) === 1, "파일이나 폴더를 고를 수 없음");
  await toPlan();
  expect(name("install-plan"), (await consents()) === "recent:0,unverified:0", `확인란이 비어 있지 않음: ${await consents()}`);
  await shot("install-plan", (await disabled("[data-testid=install-run]")) && (await count("[data-testid=plan-folder]")) === 1, "확인 없이 설치할 수 있거나 설치 폴더가 없음");
  await tick("recent");
  await tick("unverified");
  await click("[data-testid=install-run]");
  await shot("install-progress", (await count("[data-testid=resumed]")) === 1 && (await count("[data-testid=item-bytes]")) === 1 && (await count("[data-testid=install-cancel]")) === 1, "이어받기, 받은 크기, 취소 단추 중 없는 것이 있음");
  await press("Escape");
  expect(name("install-progress"), (await count("[data-testid=run-progress]")) === 1, "실행 중에 Esc로 창이 닫힘");
  await click("[data-testid=install-cancel]");
  expect(name("install-progress"), (await sent("cancel_update_run")).length === 1, "취소 요청을 보내지 않음");
  await release();
  await reveal("[data-testid=consents]");
  expect(name("install-confirm"), (await consents()) === "recent:1,unverified:1,unsigned:0", `받은 뒤의 확인란이 다름: ${await consents()}`);
  await shot("install-confirm", (await disabled("[data-testid=install-run]")) && (await count("[data-testid=install-downloaded]")) === 1, "받은 뒤의 확인 없이 설치할 수 있음");
  await flow(payload(STAGE2.install.failed));
  await tick("unsigned");
  await click("[data-testid=install-run]");
  await sleep(150);
  const [again] = await sent("execute_install_plan");
  expect(name("install-failed"), again?.planId === "install-sample" && again.consent.allow_unsigned === true, `같은 계획에 확인을 더해 보내지 않음: ${JSON.stringify(again)}`);
  await shot("install-failed", (await count("[data-testid=install-result][data-outcome=failed]")) === 1 && (await count("[data-testid=failure-component]")) === 1, "실패 이유나 받을 곳이 없음");
  await click("[data-testid=install-retry]");
  await flow(payload(STAGE2.install.done));
  await toPlan();
  await tick("recent");
  await tick("unverified");
  await click("[data-testid=install-run]");
  await sleep(150);
  await shot("install-done", (await count("[data-testid=install-result][data-outcome=succeeded]")) === 1 && (await count("[data-testid=install-show]")) === 1, "성공 화면이나 목록에서 보기 단추가 없음");
  await click("[data-testid=install-show]");
  await sleep(200);
  expect(name("install-done"), (await count("dialog[open]")) === 0 && (await text(".ak-detail-pane h2")) === "Sample Notes", "설치한 프로그램으로 이동하지 않음");

  // 설치한 뒤 목록을 읽지 못하면 결과는 두고, 다시 읽은 다음에 목록에서 보게 한다.
  await go("stage2", "");
  await flow({ result: STAGE2.install.done, snapshot: null, summary: null }, { load_initial_state: { error: { code: "scan_required" } } });
  await openInstall();
  await toFindings();
  await toPlan();
  await tick("recent");
  await tick("unverified");
  await click("[data-testid=install-run]");
  await sleep(150);
  await shot("install-unlisted", (await count("[data-testid=install-result][data-outcome=succeeded]")) === 1 && (await count("[data-testid=install-unlisted]")) === 1 && (await count("[data-testid=install-show]")) === 0, "목록을 읽지 못한 것을 알리지 않거나 목록에서 보기가 있음");
  await click("[data-testid=install-reload]");
  await sleep(120);
  expect(name("install-unlisted"), (await count("[data-testid=install-result]")) === 1 && (await count("[data-testid=install-reload]")) === 1, "다시 읽지 못하자 결과나 단추가 사라짐");
  // 오류 없이 목록만 없으면 같은 문장을 두 번 보여 주지 않는다.
  await flow(null, { load_initial_state: { snapshot: null, summary: null } });
  await click("[data-testid=install-reload]");
  await sleep(120);
  const unlisted = JSON.stringify(TEXTS[lang]["install.list_not_refreshed"]);
  await shot("install-unlisted-again", (await count("[data-testid=install-result]")) === 1 && (await count("[data-testid=install-reload]:enabled")) === 1 && (await evaluate(`document.querySelector("dialog[open]").innerText.split(${unlisted}).length - 1`)) === 1, "목록을 읽지 못했다는 안내가 한 번만 보이지 않음");
  await flow(null, { load_initial_state: STAGE2.inventory });
  await click("[data-testid=install-reload]");
  await sleep(150);
  expect(name("install-unlisted"), (await count("[data-testid=install-show]")) === 1 && (await count("[data-testid=install-unlisted]")) === 0, "목록을 다시 읽은 뒤에도 목록에서 볼 수 없음");

  // 계획을 만드는 동안에는 입력을 바꿀 수 없다.
  await go("stage2", "");
  await flow(null, { prepare_install_plan: { held: STAGE2.installPlan } });
  await openInstall();
  await toFindings();
  await click("[data-testid=install-review]");
  expect(name("install-options"), (await disabled("[data-testid=install-folder]")) && (await disabled("[data-testid=install-reason]")), "계획을 만드는 동안 폴더나 이유를 바꿀 수 있음");
  await release();

  await go("stage2installing", "");
  await flow({ held: payload(STAGE2.install.done) });
  await openInstall();
  await toFindings();
  await toPlan();
  await tick("recent");
  await tick("unverified");
  await click("[data-testid=install-run]");
  expect(name("install-applying"), (await text("[data-testid=run-progress]")).includes(SHARED[lang]["core.progress_install_place"]), "압축 파일을 설치하는데 설치 파일을 실행한다고 함");
  await shot("install-applying", (await count("[data-testid=install-cancel]")) === 0 && (await text("[data-testid=install-dialog]")).includes(t("update.not_cancellable")), "설치 중에 취소 단추가 보임");

  // 무설치로 고른 파일이 설치 파일이면 실행하지 않고, 설치 파일로 만든 새 계획을 확인받은 뒤에만 실행한다.
  const { inspection: unmarked, portable, installer, found, done } = STAGE2.unmarked;
  const toInstaller = async (replanned) => {
    await go("stage2", "");
    await flow({ held: payload(found) }, { inspect_repo: unmarked, prepare_install_plan: portable });
    await openInstall();
    await toFindings();
    await choose("[data-testid=install-asset]", portable.asset.name);
    await toPlan();
    await tick("recent");
    await click("[data-testid=install-run]");
    // 받는 동안 다음 답을 바꾼다. 앞서 기다리는 실행은 그대로 끝난다.
    await evaluate("window.finishFirst = window.releaseHeld");
    await flow({ held: payload(done) }, { inspect_repo: unmarked, prepare_install_plan: replanned });
    await evaluate("window.finishFirst()");
    await sleep(250);
  };
  await toInstaller(installer);
  const [asked] = (await sent("prepare_install_plan")).map((args) => args.request);
  expect(name("install-found-installer"), asked?.form === "installer" && asked.asset === portable.asset.name && asked.expected_repo_id === 7 && asked.reason === portable.reason && !("dir" in asked), `설치 파일로 만든 계획의 요청이 다름: ${JSON.stringify(asked)}`);
  expect(name("install-found-installer"), (await sent("execute_install_plan")).length === 0 && (await consents()) === "recent:0" && (await disabled("[data-testid=install-run]")), `확인받지 않고 설치 파일을 실행하거나 앞서 한 확인을 넘겨씀: ${await consents()}`);
  await shot("install-found-installer", (await count("[data-testid=install-found-installer]")) === 1 && (await count("[data-testid=install-folder]")) === 0 && (await text("[data-testid=plan-folder]")).includes(t("install.folder_installer")) && (await text("[data-testid=install-run]")) === t("install.run_installer"), "설치 파일이라는 안내나 실행 단추가 없거나 폴더를 물음");
  await tick("recent");
  await click("[data-testid=install-run]");
  await release();
  const [ran] = await sent("execute_install_plan");
  expect(name("install-installer-done"), ran?.planId === installer.plan_id && JSON.stringify(ran.consent) === '{"allow_recent":true}', `확인받은 설치 파일 계획을 실행하지 않음: ${JSON.stringify(ran)}`);
  await shot("install-installer-done", (await count("[data-testid=install-result][data-outcome=succeeded]")) === 1 && (await count("[data-testid=install-show]")) === 1, "설치하고 등록한 결과가 없음");

  await toInstaller(installer);
  const buttons = await evaluate("[...document.querySelectorAll('dialog[open] button')].map((b) => b.innerText.trim()).join('|')");
  expect(name("install-found-installer"), buttons === [t("common.cancel"), t("install.run_installer")].join("|"), `취소와 설치 파일 실행 말고 다른 단추가 있음: ${buttons}`);
  await click("[data-testid=install-dismiss]");
  await sleep(120);
  expect(name("install-found-installer"), (await count("dialog[open]")) === 0 && (await sent("execute_install_plan")).length === 0, "취소했는데 창이 남거나 설치 파일을 실행함");

  await toInstaller({ error: { code: "catalog_refresh_failed", params: { detail: "HTTP 503" } } });
  await shot("install-replan-error", (await count("[data-testid=install-dialog-error]")) === 1 && (await count("[data-testid=install-retry]")) === 1 && (await sent("execute_install_plan")).length === 0, "새 계획을 만들지 못했을 때 이유나 다시 시도가 없음");

  await go("stage2", "");
  await flow(payload(STAGE2.install.done), { prepare_install_plan: STAGE2.blockedPlan });
  await openInstall();
  await toFindings();
  await toPlan();
  await shot("install-blocked", (await count("[data-testid=install-blocked]")) === 1 && (await count("[data-testid=install-run]")) === 0, "막힌 계획을 실행할 수 있음");
  await go("stage2", "");
  await flow(payload(STAGE2.install.done), { inspect_repo: { error: { code: "repo_not_found" } } });
  await openInstall();
  await toFindings();
  await shot("install-error", (await count("[data-testid=install-dialog-error]")) === 1, "확인 오류가 창 안에 없음");

  // 자체 업데이트
  const self = async (sample, answers) => {
    await go(sample, "");
    await mock({ background_status: STAGE2.background.off, prepare_self_update: STAGE2.selfPlan, finish_self_update: null, cancel_update_run: true, ...answers });
    await click("[data-testid=open-settings]");
    await click("[data-testid=open-self-update]");
    await sleep(200);
  };
  await self("stage2running", { execute_self_update: { held: STAGE2.self.updated } });
  await shot("self-plan", (await text("[data-testid=self-version]")).includes("0.2.0") && (await disabled("[data-testid=self-run]")), "새 버전이 없거나 확인 없이 업데이트할 수 있음");
  await tick("recent");
  await click("[data-testid=self-run]");
  await shot("self-progress", (await count("[data-testid=self-cancel]")) === 1 && (await text("[data-testid=run-progress]")).includes(STAGE2.selfPlan.asset.name) && (await text("[data-testid=item-bytes]")).includes("11.8"), "받는 파일, 크기, 취소 단추 중 다른 것이 있음");
  await release();
  expect(name("self-restart"), (await sent("finish_self_update")).length === 0, "묻기 전에 다시 시작함");
  await shot("self-restart", (await count("[data-testid=self-finish]")) === 1 && (await count("[data-testid=self-later]")) === 1, "다시 시작을 묻지 않음");
  await click("[data-testid=self-finish]");
  expect(name("self-restart"), (await sent("finish_self_update")).length === 1, "누른 뒤에 다시 시작하지 않음");
  for (const [scene, result, finishes] of [["self-install", STAGE2.self.ready, 1], ["self-failed", STAGE2.self.failed, 0]]) {
    await self("stage2", { execute_self_update: result });
    await tick("recent");
    await click("[data-testid=self-run]");
    await sleep(150);
    await shot(scene, (await count("[data-testid=self-finish]")) === finishes && (await sent("finish_self_update")).length === 0, "결과의 단추가 다름");
  }
  await self("stage2current", { prepare_self_update: STAGE2.self.upToDate });
  await shot("self-current", (await count("[data-testid=self-blocked]")) === 1 && (await count("[data-testid=self-run]")) === 0, "최신인데 업데이트할 수 있음");
  await go("stage2", "&select=patchcrab");
  if (size[0] < 700) await click('[data-app-id="patchcrab"]');
  await mock({ prepare_self_update: STAGE2.selfPlan });
  await click("[data-testid=update-this]");
  await sleep(150);
  expect(name("self-detail"), (await count("[data-testid=self-dialog][open]")) === 1, "상세의 업데이트 단추가 자체 업데이트 창을 열지 않음");
  for (const [sample, scene] of [["stage2settled", "self-settled"], ["stage2unsettled", "self-unsettled"]]) {
    await go(sample, "");
    await shot(scene, (await text("[data-testid=settled-banner]")).includes("0.2.0"), "지난 업데이트의 결과가 없음");
    expect(name(scene), (await text('[data-app-id="patchcrab"]')).includes("0.1.0") === (sample === "stage2unsettled"), "결과와 목록의 버전이 맞지 않음");
  }

  // 주기적 확인
  const background = async (state, answers = {}) => {
    await go("stage2", "");
    await mock({ background_status: STAGE2.background[state], ...answers });
    await click("[data-testid=open-settings]");
    await sleep(150);
    await reveal("[data-testid=open-self-update]");
  };
  await background("off", { set_background_check: STAGE2.background.on });
  await shot("background-off", !(await evaluate("document.querySelector('[data-testid=background-toggle]').checked")) && (await count("#background-interval")) === 0, "처음부터 켜져 있음");
  await click("[data-testid=background-toggle]");
  await sleep(150);
  await reveal("[data-testid=open-self-update]");
  const [set] = await sent("set_background_check");
  expect(name("background-on"), set?.enabled === true && set.intervalHours === 24 && (await sent("update_settings")).length === 0, `보낸 값이 다름: ${JSON.stringify(set)}`);
  await shot("background-on", (await count("#background-interval")) === 1 && (await count("[data-testid=background-last]")) === 1, "간격이나 지난 확인이 없음");
  for (const state of ["missing", "moved", "leftover", "unknown"]) {
    await background(state);
    const reasons = state === "leftover" || state === "unknown" ? 1 : 0;
    await shot(`background-${state}`, (await count("[data-testid=background-repair]")) === 1 && (await count("[data-testid=background-problem]")) === reasons, "고치는 단추나 까닭이 없음");
  }
  await background("unsupported");
  await shot("background-unsupported", (await disabled("[data-testid=background-toggle]")) && (await count("[data-testid=background-unsupported]")) === 1, "지원하지 않는 이유가 없음");
  await background("off", { set_background_check: { error: { code: "background_register_failed", params: { detail: "access denied" } } } });
  await click("[data-testid=background-toggle]");
  await sleep(150);
  await reveal("[data-testid=open-self-update]");
  await shot("background-error", (await count("[data-testid=background-error]")) === 1, "등록 오류가 없음");

  // 고친 간격은 저장할 때 한 번만 보내고, 보내지 못하면 창과 입력을 그대로 둔다.
  const SAVE = "dialog[open] .ak-dialog-foot .ak-run-btn";
  for (const [scene, reply] of [
    ["background-save", { ...STAGE2.background.on, interval_hours: 48 }],
    ["background-save-error", { error: { code: "background_register_failed", params: { detail: "access denied" } } }],
  ]) {
    await background("on", { set_background_check: reply, update_settings: { ...SAMPLES.stage2, language: lang } });
    await choose("#background-interval", "48");
    expect(name(scene), (await sent("set_background_check")).length === 0, "저장하기 전에 간격을 바꿈");
    await click(SAVE);
    await sleep(150);
    const asked = await sent("set_background_check");
    expect(name(scene), asked.length === 1 && asked[0].enabled === true && asked[0].intervalHours === 48, `저장할 때 보낸 간격이 다름: ${JSON.stringify(asked)}`);
    const failed = scene === "background-save-error";
    expect(name(scene), (await sent("update_settings")).length === Number(!failed), "간격의 결과와 다르게 나머지 설정을 저장함");
    expect(name(scene), (await count("dialog[open]")) === Number(failed), "저장한 뒤 창이 닫히지 않거나, 저장하지 못했는데 닫힘");
    if (failed) await shot(scene, (await count("[data-testid=settings-error]")) === 1 && (await evaluate("document.querySelector('#background-interval').value")) === "48", "오류가 없거나 고친 간격이 사라짐");
  }

  // 기록과 결과의 설치 실패 이유
  /** 다음 조치가 둘 이상 적힌 카드의 수. 두 카드 모두 실패 이유의 조치를 적어야 한다. */
  const nextSteps = () => {
    const label = t("common.next_action").split("{action}")[0].trim();
    return evaluate(`[...document.querySelectorAll("dialog[open] li:has([data-testid=failure])")].map((e) => [e.innerText.split(${JSON.stringify(label)}).length - 1, Number(e.querySelector("[data-testid=next-step]")?.innerText.includes(".NET 11"))].join(":")).join()`);
  };
  await go("stage2", "&qaHistory=1");
  await shot("history-failure", (await count("dialog[open] [data-testid=failure-component]")) === 2, "기록에 실패 이유가 없음");
  expect(name("history-failure"), (await nextSteps()) === "1:1,1:1", `다음 조치가 하나가 아님: ${await nextSteps()}`);
  await go("stage2", "&qaUpdate=result");
  await reveal("dialog[open] [data-testid=failure]");
  await shot("result-failure", (await count("dialog[open] [data-testid=failure-component]")) === 2, "결과에 실패 이유가 없음");
  expect(name("result-failure"), (await nextSteps()) === "1:1,1:1", `다음 조치가 하나가 아님: ${await nextSteps()}`);
  await go("stage2resume", "&qaUpdate=running");
  await shot("running-resumed", (await count("dialog[open] [data-testid=resumed]")) === 1, "이어받기 표시가 없음");
}

/** 0.3.0에서 더한 화면: 버전 고정, 다른 버전으로 바꾸기, 설치할 버전 고르기, 찾기 */
async function checkVersions(lang, theme, size) {
  const name = (scene) => `${prefix}-${lang}-${scene}-${size[0]}${theme === "dark" ? "-dark" : ""}`;
  const go = (sample, query = "") => open(sample, lang, theme, size, query);
  const words = (key) => TEXTS[lang][key] ?? SHARED[lang][key];
  const shot = async (scene, condition, detail = "") => {
    await capture(name(scene));
    expect(name(scene), condition, detail);
  };
  const quiet = {
    get_app_icons: {},
    list_backups: { total_bytes: 0, keep_backups: true, max_count: 3, max_mb: 1024, over_limit: false, backups: [] },
    estimate_backup_sizes: {},
    preview_uninstall: { error: { code: "core_sample_unreadable" } },
    load_update_history: { entries: [], backups_by_app: {} },
  };
  const { snapshot, summary } = SAMPLES.versions;
  const mock = (answers = {}) => answer({ ...quiet, open_catalog: VERSIONED.catalog, ...answers });
  const choose = async (selector, value) => {
    await evaluate(`(() => { const e = document.querySelector(${JSON.stringify(selector)}); Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), "value").set.call(e, ${JSON.stringify(value)}); e.dispatchEvent(new Event(e.tagName === "SELECT" ? "change" : "input", { bubbles: true })); })()`);
    await sleep(150);
  };
  const disabled = (selector) => evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)})?.disabled)`);
  const checked = (selector) => evaluate(`Boolean(document.querySelector(${JSON.stringify(selector)})?.checked)`);
  const reveal = (selector) => evaluate(`document.querySelector(${JSON.stringify(selector)})?.scrollIntoView({ block: "center" })`);
  const attribute = (selector, key) => evaluate(`document.querySelector(${JSON.stringify(selector)})?.dataset[${JSON.stringify(key)}] ?? ""`);

  // 버전 고정
  await go("versions");
  const tags = await evaluate("[...document.querySelectorAll('.ak-row [data-testid=pin-tag]')].map((e) => e.dataset.state)");
  await shot("pin-list", tags.slice(0, 2).join() === "update_available,security_fix", `고정 표시가 다름: ${tags}`);
  expect(name("pin-list"), (await count("[data-select-block=pinned]")) === 2 && (await count("[data-testid=manual-badge]")) === 0, "고정한 프로그램을 고를 수 있거나 직접 업데이트하라고 함");
  expect(name("pin-list"), (await text("[data-app-id=clip-shelf]")).includes(words("pin_state.security_fix")) && (await count("[data-app-id=clip-shelf] [data-testid=security-fix-badge]")) === 0, "고정한 프로그램의 보안 수정이 드러나지 않거나 두 번 표시됨");
  await click("[data-testid=select-all]");
  expect(name("pin-list"), (await evaluate("[...document.querySelectorAll('.ak-row')].filter((e) => e.querySelector('input:checked')).map((e) => e.querySelector('[data-app-id]').dataset.appId).join()")) === "sample-mixer,sample-suite", "모두 선택이 고정한 프로그램까지 고름");
  await go("versions", "&select=clip-shelf");
  await shot("pin-security", (await attribute("[data-testid=pin-notice]", "state")) === "security_fix" && (await count("[data-testid=update-this]")) === 0 && (await evaluate(seen("[data-testid=pin-notice]"))), "고정한 동안 나온 보안 수정을 크게 알리지 않거나 바로 업데이트할 수 있음");
  await mock({ set_pinned: { snapshot: { ...snapshot, apps: snapshot.apps.map((a) => (a.id === "clip-shelf" ? { ...a, pin: null } : a)) }, summary } });
  await click("[data-testid=unpin]");
  const [unpinned] = await sent("set_pinned");
  expect(name("pin-security"), unpinned?.appId === "clip-shelf" && unpinned.pinned === false && (await count("[data-testid=pin-notice]")) === 0 && (await count("[data-testid=update-this]")) === 1, `고정을 풀어도 업데이트할 수 없음: ${JSON.stringify(unpinned)}`);
  await go("versions", "&select=canvas-note");
  await shot("pin-update", (await text("[data-testid=pin-notice]")).includes("1.4 drops") && (await count("[data-testid=pin]")) === 0, "고정한 이유가 없거나 고정 단추가 또 있음");
  await go("versions", "&select=photo-sorter");
  await mock({ set_pinned: { snapshot, summary } });
  await shot("pin-mismatch", (await attribute("[data-testid=pin-notice]", "state")) === "mismatch" && (await count("[data-testid=pin-again]")) === 1, "고정한 버전과 다르다는 안내가 없음");
  await click("[data-testid=pin-again]");
  expect(name("pin-mismatch"), (await sent("set_pinned"))[0]?.pinned === true, "지금 버전에 다시 고정하지 않음");
  await go("versions", "&select=sample-reader");
  await shot("pin-current", (await attribute("[data-testid=pin-notice]", "state")) === "current", "고정 표시가 없음");

  // 다른 버전으로 바꾸기
  await go("versions", "&select=sample-mixer");
  await mock({ list_releases: VERSIONED.listing, prepare_update_plan: VERSIONED.switchPlan });
  await click("[data-testid=choose-version]");
  await sleep(120);
  const [asked] = await sent("list_releases");
  expect(name("version-older"), asked?.target === "sample-mixer" && asked.includePrerelease === false && asked.page === 1, `릴리스 목록을 다르게 물음: ${JSON.stringify(asked)}`);
  expect(name("version-older"), await disabled("[data-testid=version-review]"), "버전을 고르기 전에 진행할 수 있음");
  expect(name("version-older"), (await evaluate("[...document.querySelectorAll('[data-testid=version-select] option:disabled')].map((e) => e.value).join()")) === "v1.3.0,v1.1.0", "설치된 버전이나 이 PC용 파일이 없는 버전을 고를 수 있음");
  await choose("[data-testid=version-select]", "v1.4.0");
  expect(name("version-older"), !(await checked("[data-testid=pin-check]")), "최신 버전을 골랐는데 고정이 켜짐");
  await choose("[data-testid=version-select]", "v1.2.0");
  await reveal("[data-testid=version-switch]");
  await shot("version-older", (await checked("[data-testid=pin-check]")) && !(await disabled("[data-testid=version-review]")), "이전 버전을 골랐는데 고정이 꺼져 있거나 진행할 수 없음");
  await click("[data-testid=version-review]");
  await sleep(150);
  const [planned] = await sent("prepare_update_plan");
  expect(name("version-confirm"), planned?.appIds.join() === "sample-mixer" && planned.version?.tag === "v1.2.0" && planned.version.pin === true, `고른 버전을 보내지 않음: ${JSON.stringify(planned)}`);
  await reveal("[data-testid=switch-downgrade]");
  await shot("version-confirm", (await count("[data-testid=switch-downgrade]")) === 1 && (await count("[data-testid=switch-known_vulnerability]")) === 1 && (await count("[data-testid=item-pin]")) === 1, "이전 버전이나 취약점 경고, 고정 표시가 없음");
  expect(name("version-confirm"), (await count(BOXES)) === 1 && (await evaluate(`document.querySelector("${RUN}").getAttribute("aria-disabled") === "true"`)), "이전 버전으로 바꾸는 확인란 없이 실행할 수 있음");
  await click(BOXES);
  await mock({ execute_update_plan: { held: {} } });
  await click(RUN);
  await sleep(120);
  expect(name("version-confirm"), (await sent("execute_update_plan"))[0]?.consents["sample-mixer"]?.allow_downgrade === true, "이전 버전 확인을 보내지 않음");
  await go("versions", "&select=sample-mixer");
  await mock({ list_releases: VERSIONED.listing });
  await click("[data-testid=choose-version]");
  await sleep(120);
  await mock({ list_releases: VERSIONED.more });
  await click("[data-testid=version-more]");
  await sleep(120);
  expect(name("version-more"), (await sent("list_releases"))[0]?.page === 2 && (await count("[data-testid=version-select] option")) === 6 && (await count("[data-testid=version-more]")) === 0, "더 이전 릴리스를 이어 붙이지 않음");
  await mock({ list_releases: VERSIONED.withPrereleases });
  await click("[data-testid=version-prereleases]");
  await sleep(120);
  await reveal("[data-testid=version-switch]");
  await shot("version-prerelease", (await sent("list_releases"))[0]?.includePrerelease === true && (await count("[data-testid=version-select] option[value='v1.5.0-beta.1']")) === 1, "시험판을 켜도 나오지 않음");
  await go("versions", "&select=sample-suite");
  await mock({ list_releases: VERSIONED.listing });
  await click("[data-testid=choose-version]");
  await sleep(120);
  await choose("[data-testid=version-select]", "v1.2.0");
  await reveal("[data-testid=version-switch]");
  await shot("version-blocked", (await count("[data-testid=version-blocked]")) === 1 && (await disabled("[data-testid=version-review]")), "설치 파일로 설치한 프로그램을 이전 버전으로 바꿀 수 있음");
  await go("versions", "&select=sample-mixer");
  await mock({ list_releases: { error: { code: "http_status", params: { status: 503 } } } });
  await click("[data-testid=choose-version]");
  await sleep(120);
  await reveal("[data-testid=version-switch]");
  await shot("version-error", (await text("[data-testid=version-error]")) === words("version_pick.error").replace("{detail}", "HTTP 503"), "릴리스를 읽지 못한 까닭이 없음");

  // 다시 그려도 버전을 고르는 칸은 하나이고, 저장소나 프로그램이 바뀌면 이전 선택이 남지 않는다.
  const { snapshot: linked, summary: linkedSummary } = SAMPLES.relinked;
  const withRepo = (full_name) => ({
    snapshot: { ...linked, apps: linked.apps.map((a) => (a.id === "battery-hub" ? { ...a, github: { ...a.github, repo: full_name.split("/")[1], full_name, html_url: `https://github.com/${full_name}` } } : a)) },
    summary: linkedSummary,
  });
  const pickers = () => count("[data-testid=version-switch]");
  await go("relinked", "&select=battery-hub");
  await reveal("[data-testid=winget-pin]");
  await shot("relinked", (await text(".ak-detail-pane")).includes("OtherMaker.BatteryHub") && (await count("[data-app-id=battery-hub]")) === 1 && !(await text(".ak-detail-pane")).includes("2.1.4"), "직접 연결한 저장소 대신 winget의 버전을 보여 주거나, 쓰지 않는 winget 패키지를 알리지 않음");
  await mock({ list_releases: VERSIONED.listing, set_pinned: withRepo("example-labs/battery-hub"), set_protection: withRepo("example-labs/battery-hub") });
  await click("[data-testid=choose-version]");
  await sleep(120);
  const drawn = [await pickers()];
  for (const id of ["sample-mixer", "sample-suite", "sample-mixer"]) {
    await evaluate(`document.querySelector('.ak-row:has([data-app-id=${id}]) input[type=checkbox]').click()`);
    await sleep(60);
    drawn.push(await pickers());
  }
  await mock({ list_releases: VERSIONED.listing, set_pinned: withRepo("example-labs/battery-hub") });
  await click("[data-testid=pin]");
  await sleep(150);
  drawn.push(await pickers());
  await choose("[data-testid=version-select]", "v1.4.0");
  await reveal("[data-testid=version-switch]");
  await shot("version-single", drawn.every((n) => n === 1) && (await pickers()) === 1, `버전을 고르는 칸이 다시 그릴 때마다 늘어남: ${drawn}`);
  await mock({ list_releases: VERSIONED.listing, set_pinned: withRepo("example-labs/battery-monitor") });
  await click("[data-testid=pin]");
  await sleep(150);
  expect(name("version-single"), (await pickers()) === 0, "저장소를 바꿨는데 이전 저장소의 버전 칸이 남음");
  await click("[data-testid=choose-version]");
  await sleep(120);
  expect(name("version-single"), (await pickers()) === 1 && (await evaluate("document.querySelector('[data-testid=version-select]').value")) === "" && (await sent("list_releases")).length === 1, "바뀐 저장소의 릴리스를 새로 읽지 않음");
  await click("[data-app-id=sample-mixer]");
  await sleep(120);
  expect(name("version-single"), (await pickers()) === 0 && (await sent("list_releases")).length === 1, "다른 프로그램으로 옮겼는데 버전 칸이 남거나 릴리스를 물음");

  // 설치할 버전 고르기
  const fresh = { ...STAGE2.inspection, installed: [] };
  await go("versions");
  await mock({ inspect_repo: fresh, list_releases: VERSIONED.installListing, prepare_install_plan: VERSIONED.olderPlan });
  await openInstall();
  await choose("[data-testid=install-repo]", "example-labs/canvas-note");
  await click("[data-testid=install-check]");
  await sleep(120);
  expect(name("install-version"), (await sent("list_releases")).length === 0 && (await count("[data-testid=install-versions]")) === 1, "고르기 전에 릴리스 목록을 물음");
  await click("[data-testid=install-versions]");
  await sleep(120);
  await reveal("[data-testid=version-picker]");
  await shot("install-version", (await text("[data-testid=version-select] option")).includes("v1.4.0") && (await count("[data-testid=pin-check]")) === 0, "최신이 기본이 아니거나 최신인데 고정을 물음");
  await mock({ inspect_repo: VERSIONED.olderInspection, list_releases: VERSIONED.installListing, prepare_install_plan: VERSIONED.olderPlan });
  await choose("[data-testid=version-select]", "v1.2.0");
  await reveal("[data-testid=version-picker]");
  expect(name("install-version-older"), (await sent("inspect_repo"))[0]?.request.tag === "v1.2.0", "고른 버전을 다시 확인하지 않음");
  await shot("install-version-older", (await checked("[data-testid=pin-check]")) && (await text("[data-testid=finding-release]")).includes("v1.2.0") && (await text("[data-testid=cautions]")).includes("CVE-2026-00000"), "고른 버전, 고정, 취약점 경고 중 없는 것이 있음");
  await click("[data-testid=install-review]");
  await sleep(120);
  const [request] = (await sent("prepare_install_plan")).map((args) => args.request);
  expect(name("install-version-plan"), request?.tag === "v1.2.0" && request.pin === true, `계획에 버전이나 고정을 보내지 않음: ${JSON.stringify(request)}`);
  await shot("install-version-plan", (await count("[data-testid=plan-pin]")) === 1 && (await text("[data-testid=install-dialog]")).includes("1.2.0"), "계획에 버전이나 고정이 없음");

  // 찾기
  await go("versions", "&view=discover");
  const cards = () => evaluate("[...document.querySelectorAll('[data-testid=discover-card]')].map((e) => e.dataset.repo.split('/')[1].slice(0, 12)).join()");
  await shot("discover-trending", (await cards()) === "clip-board-h,canvas-note,a-repository", `급상승 목록이 다름: ${await cards()}`);
  expect(name("discover-trending"), (await count("[data-testid=new-repo]")) === 1 && (await count("[data-testid=discover-installed]")) === 1 && (await count("[data-testid=discover-localized]")) === 1 && (await count("[data-testid=discover-readme]")) === 3, "새 저장소, 설치됨, 언어별 README, README 중 다른 것이 있음");
  const rows = await evaluate("new Set([...document.querySelectorAll('[data-repo=\"sample-tools/clip-board-history\"] button')].map((e) => e.offsetTop)).size");
  expect(name("discover-trending"), size[0] !== 1280 || rows === 1, `README가 둘인 카드의 단추가 ${rows}줄임`);
  expect(name("discover-trending"), (await count("[data-testid=discover-view] img")) === 0, "외부 그림을 불러옴");
  expect(name("discover-trending"), await evaluate("document.querySelector('[data-testid=discover-list]').clientWidth >= document.querySelector('[data-testid=discover-list]').scrollWidth"), "카드가 가로로 넘침");
  await click("[data-feed=new]");
  await shot("discover-new", (await cards()) === "log-reader,clip-board-h,key-box", `이 PC에서 쓸 수 없는 것이 나오거나 순서가 다름: ${await cards()}`);
  await click("[data-feed=popular]");
  await choose("[data-testid=discover-system]", "all");
  await shot("discover-popular", (await cards()).startsWith("key-box,canvas-note") && (await count("[data-testid=discover-card]")) === 5, `인기 목록이 다름: ${await cards()}`);
  await choose("[data-testid=discover-category]", "network");
  await shot("discover-filter", (await cards()) === "net-probe", `분류로 걸러지지 않음: ${await cards()}`);
  await choose("#patchcrab-search", "nothing-like-this");
  await shot("discover-empty", (await count("[data-testid=discover-reset]")) === 1, "찾은 것이 없다는 안내가 없음");
  await click("[data-testid=discover-reset]");
  expect(name("discover-empty"), (await count("[data-testid=discover-card]")) === 6, "거르기를 지워도 모두 보이지 않음");

  // 찾기에서 여는 설치 창은 GitHub에서 처음부터 다시 확인한다.
  await go("versions", "&view=discover");
  await mock({ inspect_repo: fresh });
  await click("[data-repo='sample-tools/clip-board-history'] [data-testid=discover-review]");
  await sleep(150);
  const [inspected] = (await sent("inspect_repo")).map((args) => args.request);
  await shot("discover-install", inspected?.repo === "sample-tools/clip-board-history" && inspected.expected_repo_id === 2 && !("asset" in inspected) && (await count("[data-testid=install-review]")) === 1, `저장소 번호를 보내지 않음: ${JSON.stringify(inspected)}`);
  await go("versions", "&view=discover");
  await mock({ inspect_repo: VERSIONED.mismatch });
  await click("[data-repo='sample-tools/clip-board-history'] [data-testid=discover-review]");
  await sleep(150);
  await shot("discover-mismatch", (await count("[data-testid=install-review]")) === 0 && (await count("[data-testid=install-versions]")) === 0 && (await count("[data-testid=install-asset]")) === 0 && (await text("[data-testid=cautions]")) === words("core.caution_repo_mismatch"), "다른 저장소로 바뀌었는데 설치할 수 있음");
  await go("versions", "&view=discover");
  await click("[data-testid=discover-show]");
  expect(name("discover-show"), (await text(".ak-detail-pane h2")) === "Canvas Note" && (await count("[data-testid=discover-view]")) === 0, "설치된 프로그램으로 이동하지 않음");

  await go("catalogold", "&view=discover");
  await mock({ open_catalog: VERSIONED.catalog });
  expect(name("discover-expired"), (await count("[data-feed=trending]")) === 0, "내용이 없는 목록이 보임");
  await shot("discover-expired", (await count("[data-testid=discover-expired]")) === 1 && (await count("[data-testid=discover-problem]")) === 1 && (await text("[data-testid=discover-removed]")).includes(words("catalog_removed_reason.archived_or_removed")) && (await count("[data-testid=discover-card]")) > 0, "지난 목록의 안내가 없거나 목록이 사라짐");
  await shot("discover-link", (await count("[data-testid=open-install]")) === 1 && (await evaluate("(() => { const b = document.querySelector('[data-testid=open-install]').getBoundingClientRect(); return b.left >= 0 && b.right <= innerWidth && b.height > 0; })()")), "링크로 설치하는 단추가 없거나 화면 밖에 있음");
  await click("[data-testid=discover-refresh]");
  expect(name("discover-expired"), (await sent("open_catalog"))[0]?.refresh === true && (await count("[data-testid=discover-expired]")) === 0, "새 목록을 받지 않음");

  // 목록을 불러오는 중이거나 받지 못해도 주소로 설치할 수 있다.
  await go("versions");
  await mock({ open_catalog: { held: VERSIONED.catalog } });
  await evaluate("[...document.querySelectorAll('.ak-nav')].at(-1).click()");
  await sleep(200);
  await shot("discover-loading", (await count("[data-testid=open-install]")) === 1 && (await count("main progress")) === 1, "불러오는 동안 링크로 설치하는 단추가 없음");
  await go("versions");
  await mock({ open_catalog: { error: { code: "catalog_refresh_failed", params: { detail: "HTTP 503" } } } });
  await openInstall();
  expect(name("discover-error"), (await count("[data-testid=install-repo]")) === 1, "목록을 받지 못하면 링크로 설치할 수 없음");
  await press("Escape");
  await shot("discover-error", (await count("[data-testid=open-install]")) === 1 && (await count("[data-testid=discover-refresh]")) === 1, "목록을 받지 못했을 때 단추가 없음");
}

async function checkLinux(lang, size) {
  const name = (scene) => `${prefix}-${lang}-linux-${scene}-${size[0]}`;
  const go = (query) => open("linux", lang, "light", size, query);
  const shot = async (scene) => {
    await capture(name(scene));
    const found = WINDOWS_WORDS.exec(await evaluate("document.body.innerText + [...document.querySelectorAll('[title],[aria-label],[placeholder]')].map((e) => [e.title, e.ariaLabel, e.placeholder].join(' ')).join(' ')"));
    expect(name(scene), !found, `Windows에만 있는 말이 보임: ${found?.[0]}`);
  };

  await open("first_linux", lang, "light", size);
  await shot("first");
  await go("&select=sample-editor");
  await shot("list");
  expect(name("list"), await evaluate(seen("[data-testid=index-banner] button")), "오래된 패키지 목록 안내가 보이지 않음");
  const refresh = await doubleClick("document.querySelector('[data-testid=index-banner] button')");
  expect(name("list"), refresh === "refresh_package_index", `패키지 목록을 연속으로 누르면 여러 번 받음: ${refresh}`);
  await go("&select=sample-player");
  await shot("snap");
  expect(name("snap"), await evaluate(seen("[data-testid=previous-value]")), "이전에 확인한 값이라는 안내가 없음");
  await go("&select=org.example.Viewer");
  await shot("flatpak");
  await go("&select=runtimes");
  await shot("runtimes");
  expect(name("runtimes"), (await text("[data-testid=detail-version]")).includes("12") && !(await text("[data-testid=detail-version]")).includes("→") && (await count("#risk-tier-select")) === 0, "런타임 묶음에 버전 화살표나 영향이 나옴");
  expect(name("runtimes"), !(await evaluate("document.body.innerText.includes('org.example.Platform')")), "런타임의 커밋을 줄이지 않고 모두 보여 줌");
  await go("&tab=system");
  await shot("tab");
  expect(name("tab"), (await evaluate("document.querySelectorAll('.ak-row').length")) >= 3 && !(await evaluate("document.querySelector('[data-app-id=sample-tool]')")), "배포판 패키지만 거르지 않음");

  await go("&qaUpdate=confirm");
  await shot("confirm");
  expect(name("confirm"), /(?=[^]*libsample1)(?=[^]*sample-old)/.test(await text("[data-testid=also-changed]")), "함께 바뀌는 패키지가 없음");
  expect(name("confirm"), (await evaluate("document.querySelectorAll('[data-testid=start-checks] input').length")) === 1, "함께 바뀌는 패키지의 확인란 없음");
  await click(RUN);
  expect(name("confirm"), await evaluate("document.activeElement?.dataset.testid === 'also-changed'"), "꺼진 단추를 눌러도 함께 바뀌는 패키지의 카드로 이동하지 않음");
  expect(name("confirm"), (await text("[data-testid=also-changed]")).includes("Sample Editor") && (await evaluate("document.querySelector('[data-testid=review-group]') === null")), "함께 바뀌는 패키지의 카드에 프로그램 이름이 없거나, 경고 없는 프로그램이 경고 묶음에 있음");
  await click("[data-testid=start-checks] input");
  expect(name("confirm"), await evaluate(`document.querySelector("${RUN}").getAttribute("aria-disabled") === "false"`), "확인란을 골라도 실행할 수 없음");
  await open("linux_phased", lang, "light", size, "&qaUpdate=confirm");
  await shot("phased");
  const [phased, recent] = await evaluate("[...document.querySelectorAll('[id^=\"update-item-\"][id$=\"-body\"]')].map((e) => e.innerText)");
  const recentText = (n) => (TEXTS[lang]["update.recent"][n === 1 ? "one" : "other"] ?? TEXTS[lang]["update.recent"]).replace("{count}", n);
  expect(name("phased"), phased.includes(SHARED[lang]["core.system_package_phased"]) && !phased.includes(recentText(0)) && recent.includes(recentText(1)), `나누어 배포하는 패키지를 최근 출시로 표시함: ${phased}`);
  expect(name("phased"), (await evaluate("document.querySelectorAll('[data-testid=start-checks] input').length")) === 1 && (await evaluate(`document.querySelector("${RUN}").getAttribute("aria-disabled") === "true"`)), "차례가 오기 전에 설치한다는 확인란 없이 실행할 수 있음");
  await click("[data-testid=start-checks] input");
  await answer({ execute_update_plan: { held: {} } });
  await click(RUN);
  await sleep(120);
  const consents = (await sent("execute_update_plan"))[0]?.consents;
  const given = Object.values(consents ?? {}).map((c) => [c.allow_phased, c.allow_recent].join());
  expect(name("phased"), given.join(" ") === "true,false false,true", `동의를 받은 항목에만 보내지 않음: ${JSON.stringify(consents)}`);
  await go("&qaUpdate=result");
  await shot("result");
  expect(name("result"), await evaluate("document.querySelector('[data-testid=continue-as-admin]') === null"), "Linux에서 관리자 권한으로 이어서 하는 단추가 나옴");

  await go("&select=sample-editor&qaUninstall=1");
  await shot("uninstall");
  expect(name("uninstall"), (await text("dialog[open]")).includes("sample-editor-plugins, sample-suite"), "함께 지워지는 패키지가 없음");
  await go("&qaSettings=1");
  await shot("settings");
  await go("&qaRegister=1");
  await shot("register");
  await answer({ "plugin:dialog|open": "/home/user/Applications/Sample.AppImage" });
  await type("#register-name-input", "Sample");
  await click("dialog[open] form button");
  await sleep(120);
  expect(name("register"), (await sent("plugin:dialog|open"))[0]?.options.filters === undefined && (await evaluate("document.querySelector('#register-path-input').value")).endsWith(".AppImage"), "Linux에서 확장자가 exe가 아닌 실행 파일을 고를 수 없음");
  await go("&qaHistory=1");
  await shot("history");
}

try {
  const [lang, kind, width, part] = process.env.SCREENS_JOB.split("-");
  const size = SIZES.find(([w]) => w === Number(width));
  await (kind === "linux" ? checkLinux(lang, size) : kind === "preview" ? takePreview(lang, size) : part === "confirm" ? checkConfirm(lang, kind, size) : part === "feedback" ? checkFeedback(lang, kind, size) : part === "added" ? checkAdded(lang, kind, size) : part === "versions" ? checkVersions(lang, kind, size) : checkRest(lang, kind, size));
  // 사용자의 확장이 연 탭일 수 있으므로 주소는 적지 않는다.
  const pages = (await openPages()).length;
  expect(process.env.SCREENS_JOB, pages === 1, `점검하지 않는 탭이 ${pages - 1}개 열림. 브라우저가 계정에 로그인했거나 확장을 설치했는지 확인`);
} finally {
  socket.close();
  browser.kill();
  server.close();
  // 브라우저의 하위 프로세스가 끝나기 전에는 지울 수 없다.
  await new Promise((resolve) => (browser.exitCode === null && browser.signalCode === null ? browser.once("exit", resolve) : resolve()));
  fs.rmSync(profile, { recursive: true, force: true, maxRetries: 25, retryDelay: 200 });
}
failures.forEach((failure) => console.log("실패", failure));
console.log(`통과 ${passed}건, 문제 ${failures.length}건`);
process.exit(failures.length > 0 ? 1 : 0);
