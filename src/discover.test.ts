/**
 * @file discover.test.ts
 * @brief 찾기 화면의 목록 거르기 시험(`npm test`, 예시 자료만 사용)
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { DEFAULT_FILTER, activeFeed, blurb, findItems, shownFeeds, systemLabels, type DiscoverFilter } from "./discover.ts";
import type { CatalogItem, CatalogView } from "./types.ts";

const item = (repo_id: number, repo: string, extra: Partial<CatalogItem> = {}) =>
  ({ repo_id, repo, name: repo.split("/")[1], description: "A tool", blurbs: { en: "Edits text", ja: "テキスト編集" }, category: "utilities", platforms: ["windows-x64"], fits_this_pc: true, ...extra }) as CatalogItem;

const view = (feeds: Partial<CatalogView["feeds"]>) =>
  ({
    feeds: { trending: [], new_releases: [], popular: [], ...feeds },
    entries: [item(1, "acme/one"), item(2, "acme/two", { category: "media", platforms: ["linux-x64"], fits_this_pc: false }), item(3, "other/three", { blurbs: { en: "Plays music" } })],
  }) as unknown as CatalogView;

const found = (feeds: Partial<CatalogView["feeds"]>, filter: Partial<DiscoverFilter>, query = "", language: "ja" | "en" = "en") =>
  findItems(view(feeds), { ...DEFAULT_FILTER, ...filter }, query, language).map((i) => i.repo_id);

test("empty feeds are hidden and the first feed with apps opens", () => {
  assert.deepEqual(shownFeeds(view({ popular: [1] })), ["popular", "all"]);
  assert.equal(activeFeed(view({ popular: [1] }), DEFAULT_FILTER), "popular");
  assert.equal(activeFeed(view({ popular: [1] }), { ...DEFAULT_FILTER, feed: "trending" }), "popular");
  assert.equal(activeFeed(view({}), DEFAULT_FILTER), "all");
  // 목록에 없는 번호만 있으면 비어 있는 것과 같다.
  assert.deepEqual(shownFeeds(view({ trending: [99] })), ["all"]);
});

test("a feed keeps its own order and drops apps for other systems", () => {
  assert.deepEqual(found({ popular: [3, 2, 1, 99] }, {}), [3, 1]);
  assert.deepEqual(found({ popular: [3, 2, 1] }, { system: "all" }), [3, 2, 1]);
  assert.deepEqual(found({}, { feed: "all", system: "linux" }), [2]);
  assert.deepEqual(found({}, { feed: "all", system: "all", category: "media" }), [2]);
});

test("search looks at the repository and the text shown in this language", () => {
  assert.deepEqual(found({}, { feed: "all" }, " OTHER/ "), [3]);
  assert.deepEqual(found({}, { feed: "all" }, "編集", "ja"), [1]);
  assert.deepEqual(found({}, { feed: "all" }, "music", "ja"), [3]);
  assert.deepEqual(found({}, { feed: "all" }, "編集", "en"), []);
});

test("text falls back to English, then to the repository description", () => {
  assert.equal(blurb(item(1, "a/b"), "ko"), "Edits text");
  assert.equal(blurb(item(1, "a/b", { blurbs: {} }), "ja"), "A tool");
});

test("systems are listed once and name the CPU only when it matters", () => {
  assert.deepEqual(systemLabels(["linux-x64", "windows-x64"]), ["Windows", "Linux"]);
  assert.deepEqual(systemLabels(["windows-x64", "windows-arm64"]), ["Windows (x64, ARM64)"]);
  assert.deepEqual(systemLabels(["linux-arm64"]), ["Linux (ARM64)"]);
  assert.deepEqual(systemLabels([]), []);
});
