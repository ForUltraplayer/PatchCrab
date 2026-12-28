/**
 * @file sort.ts
 * @brief 목록 정렬. `status`는 상태별 묶음, `name`과 `date`는 한 줄 목록이다.
 */
import type { AppEntry } from "./types.ts";

export const SORT_KEYS = ["status", "name", "date"] as const;
export type SortKey = (typeof SORT_KEYS)[number];

export function parseSort(raw: string | null | undefined): SortKey {
  return SORT_KEYS.find((key) => key === raw) ?? "status";
}

/** 설치한 때. 등록 정보에 없으면 PatchCrab이 처음 본 때를 쓴다. 읽을 수 없으면 `null`이다. */
export function installTime(app: Pick<AppEntry, "installed_at" | "first_seen_at">): number | null {
  const time = Date.parse(app.installed_at || app.first_seen_at || "");
  return Number.isNaN(time) ? null : time;
}

/** 상태순은 묶음이 순서를 정하므로 받은 순서를 그대로 둔다. */
export function sortApps<T extends Pick<AppEntry, "id" | "name" | "installed_at" | "first_seen_at">>(
  apps: T[],
  key: SortKey,
  language: string,
): T[] {
  if (key === "status") return apps;
  const byName = (a: T, b: T) =>
    a.name.localeCompare(b.name, language, { sensitivity: "base", numeric: true }) || a.id.localeCompare(b.id);
  if (key === "name") return [...apps].sort(byName);
  // 최근 것이 위에 온다. 날짜가 없는 것은 맨 뒤에 둔다.
  return [...apps].sort((a, b) => (installTime(b) ?? -Infinity) - (installTime(a) ?? -Infinity) || byName(a, b));
}
