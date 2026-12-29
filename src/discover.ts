/**
 * @file discover.ts
 * @brief 찾기 화면의 목록 거르기와 표시 규칙(화면과 시험이 함께 쓰는 순수 함수)
 */
import type { Language } from "./languages.ts";
import type { CatalogCategory, CatalogItem, CatalogPlatform, CatalogView } from "./types.ts";

export const FEEDS = ["trending", "new", "popular", "all"] as const;
export type Feed = (typeof FEEDS)[number];
export const SYSTEMS = ["this_pc", "all", "windows", "linux"] as const;
export type System = (typeof SYSTEMS)[number];

export interface DiscoverFilter {
  /** 고르기 전에는 `null`이고, 내용이 있는 첫 목록을 보여 준다. */
  feed: Feed | null;
  category: CatalogCategory | "";
  system: System;
}

export const DEFAULT_FILTER: DiscoverFilter = { feed: null, category: "", system: "this_pc" };

function feedItems(view: CatalogView, feed: Feed): CatalogItem[] {
  if (feed === "all") return view.entries;
  const byId = new Map(view.entries.map((entry) => [entry.repo_id, entry]));
  return view.feeds[feed === "new" ? "new_releases" : feed].flatMap((id) => byId.get(id) ?? []);
}

/** 내용이 없는 목록은 보여 주지 않는다. 앱에 들어 있는 목록에는 급상승 자료가 없을 수 있다. */
export function shownFeeds(view: CatalogView): Feed[] {
  return FEEDS.filter((feed) => feed === "all" || feedItems(view, feed).length > 0);
}

export function activeFeed(view: CatalogView, filter: DiscoverFilter): Feed {
  const shown = shownFeeds(view);
  return filter.feed && shown.includes(filter.feed) ? filter.feed : shown[0];
}

/** 이 언어의 소개가 없으면 영어 소개를, 그것도 없으면 저장소 소개를 쓴다. */
export function blurb(item: CatalogItem, language: Language): string {
  return item.blurbs[language] || item.blurbs.en || item.description;
}

function runsOn(item: CatalogItem, system: System): boolean {
  if (system === "all") return true;
  return system === "this_pc" ? item.fits_this_pc : item.platforms.some((platform) => platform.startsWith(system));
}

export function findItems(view: CatalogView, filter: DiscoverFilter, query: string, language: Language): CatalogItem[] {
  const words = query.trim().toLowerCase();
  return feedItems(view, activeFeed(view, filter)).filter(
    (item) =>
      (!filter.category || item.category === filter.category) &&
      runsOn(item, filter.system) &&
      [item.repo, item.name, item.description, blurb(item, language)].some((text) => text.toLowerCase().includes(words)),
  );
}

/** 운영체제마다 한 번씩 적는다. x64만 있으면 CPU를 적지 않는다. */
export function systemLabels(platforms: readonly CatalogPlatform[]): string[] {
  return (["Windows", "Linux"] as const).flatMap((system) => {
    const cpus = (["x64", "arm64"] as const).filter((cpu) => platforms.includes(`${system.toLowerCase() as "windows" | "linux"}-${cpu}`));
    if (cpus.length === 0) return [];
    return cpus.includes("arm64") ? `${system} (${cpus.map((cpu) => (cpu === "arm64" ? "ARM64" : "x64")).join(", ")})` : system;
  });
}
