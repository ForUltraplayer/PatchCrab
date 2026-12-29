/**
 * @file installVersions.test.ts
 * @brief 설치 창에서 패키지를 바꿔도 버전 목록에 이전 패키지의 릴리스가 남거나 겹치지 않는지 확인
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { createRootElement, fire } from "../scripts/test-dom.mjs";
import type { InstallRequest, ReleaseListing, RepoInspection } from "./types.ts";

const { act, createElement } = await import("react");
const { createRoot } = await import("react-dom/client");
const { InstallDialog } = await import("./components/InstallDialog.tsx");

const release = (tag: string) => ({ tag, published_at: "2026-01-01T00:00:00Z", prerelease: false, usable: true, relation: null });
const listing = (name: string, page: number) => ({ page, has_more: page === 1, releases: [1, 2].map((n) => release(`${name}@${page}.${n}`)) }) as unknown as ReleaseListing;
const inspection = (name: string) =>
  ({
    repo: { full_name: "acme/mono", html_url: "https://github.com/acme/mono", stars: 1 },
    release: null,
    package: name,
    packages: ["app-a", "app-b"],
    is_recent: false,
    assets: [],
    installed: [],
    cautions: [],
    recommended_asset: null,
    verification: null,
    signature_files: [],
  }) as unknown as RepoInspection;

test("the version list starts over when the package changes from A to B and back to A", async () => {
  const asked: string[] = [];
  const problems: string[] = [];
  const { error } = console;
  console.error = (...args: unknown[]) => void problems.push(args.join(" "));
  Object.assign(globalThis, {
    __TAURI_INTERNALS__: {
      invoke: async (command: string, args: { request: InstallRequest; package: string; page: number }) => {
        if (command === "inspect_repo") return inspection(args.request.package ?? "app-a");
        assert.equal(command, "list_releases");
        asked.push(`${args.package} ${args.page}`);
        return listing(args.package, args.page);
      },
    },
  });
  const element = createRootElement();
  const root = createRoot(element as unknown as HTMLElement);
  const nothing = () => {};
  const one = (testId: string) => {
    const found = element.all(testId);
    assert.equal(found.length, 1, testId);
    return found[0];
  };
  const settle = (work: () => void) =>
    act(async () => {
      work();
      await new Promise((resolve) => setTimeout(resolve, 5));
    });
  const tags = () => one("version-select").options.map((option: { attributes: { value: string } }) => option.attributes.value).filter(Boolean);
  const page = (name: string, n: number) => [`${name}@${n}.1`, `${name}@${n}.2`];
  try {
    const props = { open: true, preset: { repo: "acme/mono", repoId: 1 }, linux: false, progress: null, onReload: async () => true };
    await settle(() => root.render(createElement(InstallDialog, { ...props, onClose: nothing, onFinished: nothing, onRunEnd: nothing, onShowApp: nothing })));
    await settle(() => fire(element, one("install-versions"), "click"));
    await settle(() => fire(element, one("version-more"), "click"));
    assert.deepEqual(tags(), [...page("app-a", 1), ...page("app-a", 2)]);

    await settle(() => fire(element, one("install-package"), "change", "app-b"));
    assert.deepEqual(tags(), page("app-b", 1));
    await settle(() => fire(element, one("install-package"), "change", "app-a"));
    assert.deepEqual(tags(), page("app-a", 1));
    assert.equal(element.all("version-picker").length, 1);
    assert.deepEqual(asked, ["app-a 1", "app-a 2", "app-b 1", "app-a 1"]);
    // React는 겹친 key를 console.error로 알린다.
    assert.deepEqual(problems, []);
  } finally {
    await settle(() => root.unmount());
    console.error = error;
  }
});
