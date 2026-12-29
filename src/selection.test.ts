/**
 * @file selection.test.ts
 * @brief 영향별 필터와 선택 규칙 시험(`npm test`, 예시 자료만 사용)
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  canChooseVersion,
  canDowngrade,
  canPin,
  canSkipVersion,
  canUpdate,
  countHidden,
  countImpacts,
  filesMissing,
  impactOf,
  isRuntimeBundle,
  isSystemManager,
  keepSelectable,
  matchesImpact,
  needsOwnUpdate,
  newerEntry,
  pickDetail,
  rollbackCapable,
  runBarHint,
  selectAllState,
  selectAllTargets,
  selectBlock,
  selectionAfterRun,
  toggleSelectAll,
  wingetActions,
} from "./selection.ts";
import type { AppEntry, UpdateRiskInfo } from "./types.ts";

const RISK: Record<string, UpdateRiskInfo> = {
  low: { tier: "easy", reason: "", source: "auto" },
  medium: { tier: "one_by_one", reason: "", source: "auto" },
  high: { tier: "when_needed", reason: "", source: "auto" },
  unknown: { tier: "one_by_one", unclassified: true, reason: "", source: "auto" },
};

function app(id: string, impact: string, extra: Partial<AppEntry> = {}): AppEntry {
  return {
    id,
    name: id,
    status: "outdated",
    management: "github",
    update_risk: RISK[impact],
    ...extra,
  } as AppEntry;
}

const tool = (id: string, command: string | null) =>
  app(id, "medium", {
    management: "npm",
    package: { manager: "npm", name: id, origin: "public_registry", update_command: command } as AppEntry["package"],
  });

const changedOwner = { owner_changed: true } as AppEntry["github"];
const APPS = [
  app("low-1", "low"),
  app("low-2", "low"),
  app("medium-1", "medium"),
  app("high-1", "high"),
  app("high-2", "high"),
  app("unknown-1", "unknown"),
  app("protected", "low", { protected: true }),
  app("protected-high", "high", { protected: true }),
  app("moved", "low", { github: changedOwner }),
  app("no-file", "low", { no_update_file: true }),
  tool("npm-ok", "npm install -g npm-ok@2.0.0"),
  tool("npm-private", null),
  app("itself", "high", { itself: true }),
];

test("filters and counts use the same rule", () => {
  assert.equal(impactOf({}), "unknown");
  const counts = countImpacts(APPS);
  assert.deepEqual(counts, { low: 5, medium: 3, high: 4, unknown: 1 });
  const shown = (...active: Parameters<typeof matchesImpact>[1][number][]) =>
    APPS.filter((a) => matchesImpact(a, active)).length;
  assert.equal(shown(), APPS.length);
  assert.equal(shown("low"), counts.low);
  assert.equal(shown("high", "unknown"), counts.high + counts.unknown);
  assert.equal(shown("low", "medium", "high", "unknown"), APPS.length);
});

test("select all skips high impact, protected, moved and unrunnable rows but keeps npm and uv", () => {
  const all = selectAllTargets(APPS, []);
  assert.deepEqual(all.ids, ["low-1", "low-2", "medium-1", "unknown-1", "npm-ok"]);
  assert.equal(all.highExcluded, 2);
  // 영향 큼과 다른 영향을 함께 켜면 직접 고른 것으로 보지 않는다.
  assert.equal(selectAllTargets(APPS, ["high", "low"]).highExcluded, 2);
});

test("high-only filter allows selecting high impact but never protected rows", () => {
  const shown = APPS.filter((a) => matchesImpact(a, ["high"]));
  assert.deepEqual(selectAllTargets(shown, ["high"]), {
    ids: ["high-1", "high-2"],
    highExcluded: 0,
    removesFirstExcluded: 0,
  });
});

test("hidden rows are neither selected nor cleared", () => {
  const low = APPS.filter((a) => matchesImpact(a, ["low"]));
  const { ids: targets } = selectAllTargets(low, ["low"]);
  const selected = toggleSelectAll(low, targets, ["medium-1"]);
  assert.deepEqual(selected, ["medium-1", "low-1", "low-2"]);
  assert.equal(countHidden(selected, low), 1);
  assert.deepEqual(toggleSelectAll(low, targets, selected), ["medium-1"]);
});

test("partial selection is mixed", () => {
  const { ids: targets } = selectAllTargets(APPS, []);
  assert.equal(selectAllState(APPS, targets, []), "none");
  assert.equal(selectAllState(APPS, targets, ["low-1"]), "some");
  assert.equal(selectAllState(APPS, targets, ["high-1"]), "some");
  assert.equal(selectAllState(APPS, targets, targets), "all");
  assert.equal(selectAllState(APPS, targets, [...targets, "high-1"]), "all");
  // 고를 수 있는 항목이 없으면 전체 체크 칸을 두지 않는다.
  assert.deepEqual(selectAllTargets([APPS[6], APPS[11]], []).ids, []);
});

test("reports why a row cannot be selected", () => {
  assert.deepEqual(
    ["low-1", "protected", "no-file", "npm-ok", "npm-private", "moved", "itself"].map((id) =>
      selectBlock(APPS.find((a) => a.id === id)!),
    ),
    [null, "protected", "no_file", null, "tool", null, "itself"],
  );
  const updated = APPS.map((a) => (a.id === "low-1" ? { ...a, status: "up_to_date" as const } : a));
  assert.deepEqual(keepSelectable(["low-1", "low-2", "protected", "gone"], updated), ["low-2"]);
});

test("updates that remove the current version first are picked by hand, blocked ones never", () => {
  const winget = (id: string, impact: string, fields: Partial<NonNullable<AppEntry["winget"]>>) =>
    app(id, impact, {
      management: "winget",
      winget: { package_id: id, available_version: "2.0", ...fields } as AppEntry["winget"],
    });
  const rows = [
    winget("plain", "low", { upgrade_behavior: "install", found_by_id: true }),
    winget("unread", "low", { upgrade_behavior: "unknown" }),
    winget("removes", "low", { upgrade_behavior: "uninstall_previous" }),
    winget("may-remove", "high", { upgrade_behavior: "may_uninstall_previous" }),
    winget("denied", "low", { upgrade_behavior: "deny" }),
    winget("not-found", "low", { upgrade_behavior: "install", found_by_id: false }),
    // winget에 새 버전이 없으면 GitHub로 업데이트하므로 winget의 사정은 상관없다.
    winget("github", "low", { available_version: null, upgrade_behavior: "deny" }),
  ];
  assert.deepEqual(selectAllTargets(rows, []), {
    ids: ["plain", "unread", "github"],
    highExcluded: 0,
    removesFirstExcluded: 2,
  });
  // 영향 큼만 걸러 보아도 한꺼번에 고르지 않는다.
  assert.deepEqual(selectAllTargets([rows[3]], ["high"]).ids, []);
  assert.deepEqual(rows.map(selectBlock), [null, null, null, null, "upgrade_denied", "not_found", null]);
  assert.deepEqual(keepSelectable(["removes", "denied"], rows), ["removes"]);
});

test("detail follows the list when the selected row disappears", () => {
  assert.equal(pickDetail("high-1", APPS, APPS)?.id, "high-1");
  assert.equal(pickDetail("winget-app", APPS.slice(2), APPS.slice(2))?.id, "medium-1");
  assert.equal(pickDetail("winget-app", [], []), null);
  // 접은 묶음에 있는 항목은 목록에 남아 있으므로 상세도 그대로 둔다.
  assert.equal(pickDetail("low-1", APPS, [])?.id, "low-1");
});

test("only items that could be undone with kept backups blame the setting", () => {
  const system = (manager: "apt" | "flatpak" | "snap", revision: string | null) => ({ manager, revision }) as AppEntry["system_package"];
  assert.deepEqual((["github_portable", "npm", "uv", "winget", "github_installer"] as const).map((m) => rollbackCapable(m, null)), [true, true, true, false, false]);
  assert.equal(rollbackCapable("snap", system("snap", "42")), true);
  assert.equal(rollbackCapable("snap", system("snap", null)), false);
  assert.equal(rollbackCapable("flatpak", system("flatpak", "a".repeat(64))), true);
  assert.equal(rollbackCapable("flatpak", system("flatpak", "26.0")), false);
  assert.equal(rollbackCapable("flatpak", system("flatpak", null)), false);
  assert.equal(rollbackCapable("apt", system("apt", "1.4.0-1")), false);
});

test("only apt, flatpak and snap are system package managers", () => {
  assert.deepEqual(["apt", "flatpak", "snap", "npm", "github_deb", null].map(isSystemManager), [true, true, true, false, false, false]);
});

test("the detail button and the list checkbox follow the same rule", () => {
  APPS.concat([app("current", "low", { status: "up_to_date" }), app("skipped", "low", { skipped_version: "2.0" })]).forEach((a) =>
    assert.equal(canUpdate(a), keepSelectable([a.id], [a]).length === 1, a.id));
});

test("an up-to-date app has no version to skip, but a skip can still be undone", () => {
  assert.equal(canSkipVersion(app("new", "low", { latest_version_display: "2.0" })), true);
  assert.equal(canSkipVersion(app("same", "low", { status: "up_to_date", latest_version_display: "2.0" })), false);
  assert.equal(canSkipVersion(app("none", "low")), false);
  assert.equal(canSkipVersion(app("undo", "low", { status: "up_to_date", skipped_version: "2.0" })), true);
});

test("the run bar explains why nothing is selected", () => {
  const ready = app("ready", "low");
  const pinned = tool("pinned", null);
  const current = app("current", "low", { status: "up_to_date" });
  assert.equal(runBarHint([ready, current], [ready]), "pick");
  assert.equal(runBarHint([ready, current], [current]), "hidden");
  assert.equal(runBarHint([pinned, current], [pinned]), "blocked");
  assert.equal(runBarHint([current], [current]), "nothing");
});

test("updating one app from its detail keeps the selection in the list", () => {
  assert.deepEqual(selectionAfterRun(["a", "b"], ["c"], []), ["a", "b"]);
  assert.deepEqual(selectionAfterRun(["a", "b", "c"], ["a", "b"], ["b"]), ["c", "b"]);
});

test("only the flatpak runtime entry is a bundle", () => {
  const system = (manager: string, name: string) =>
    app(name, "low", { system_package: { manager, name } as AppEntry["system_package"] });
  assert.equal(isRuntimeBundle(system("flatpak", "runtimes")), true);
  assert.equal(isRuntimeBundle(system("flatpak", "org.demo.App")), false);
  assert.equal(isRuntimeBundle(system("apt", "runtimes")), false);
});

test("winget can be unlinked and linked again only on entries that can be matched back", () => {
  const linked = { registry_arp_id: "arp", winget: { package_id: "Sample.App" } as AppEntry["winget"] };
  assert.deepEqual(wingetActions(app("a", "low", linked)), { linked: "Sample.App", restore: null });
  assert.deepEqual(wingetActions(app("b", "low", { ...linked, registry_arp_id: null })), { linked: null, restore: null });
  const unlinked = { registry_arp_id: "arp", winget_unlinked: true, unlinked_winget_id: "Sample.App" };
  assert.deepEqual(wingetActions(app("c", "low", unlinked)), { linked: null, restore: "Sample.App" });
  assert.deepEqual(wingetActions(app("d", "low", { ...unlinked, unlinked_winget_id: null })), { linked: null, restore: null });
  // 직접 연결한 저장소를 먼저 쓰느라 쓰지 않는 패키지도 다시 고를 수 있다. 제거 목록에 없으면 고른 ID를 저장할 수 없다.
  const unused = { registry_arp_id: "arp", other_winget: { package_id: "Other.App" } as AppEntry["other_winget"] };
  assert.deepEqual(wingetActions(app("e", "low", { ...unused, sources: ["registry", "winget"] })), { linked: null, restore: "Other.App" });
  assert.deepEqual(wingetActions(app("f", "low", { ...unused, sources: ["winget"] })), { linked: null, restore: null });
});

test("only a confirmed absence of files is flagged", () => {
  assert.equal(filesMissing(app("a", "low", { install_health: { missing_files: true, missing: [] } })), true);
  assert.equal(filesMissing(app("b", "low", { install_health: { missing_files: false, missing: [{ role: "uninstaller", path: "x" }] } })), false);
  assert.equal(filesMissing(app("c", "low")), false);
});

test("the newer separate entry is found only while it is listed", () => {
  const apps = [app("old", "low", { superseded_by: { app_id: "new", name: "New", version: "2" } }), app("new", "low")];
  assert.equal(newerEntry(apps[0]!, apps)?.id, "new");
  assert.equal(newerEntry(apps[0]!, [apps[0]!]), null);
  assert.equal(newerEntry(apps[1]!, apps), null);
});

test("pinned apps are never picked, even with a security fix", () => {
  const pin = { version: "1.0", pinned_at: "", state: "security_fix", matches: true } as AppEntry["pin"];
  const apps = [app("free", "low"), app("held", "low", { pin })];
  assert.equal(selectBlock(apps[1]), "pinned");
  assert.equal(canUpdate(apps[1]), false);
  assert.deepEqual(selectAllTargets(apps, []).ids, ["free"]);
  assert.deepEqual(keepSelectable(["free", "held"], apps), ["free"]);
  // 고정은 풀면 되므로 직접 업데이트하라고 하지 않는다.
  assert.equal(needsOwnUpdate("pinned"), false);
  assert.equal(needsOwnUpdate("no_file"), true);
});

test("pin and version buttons appear only where they work", () => {
  const github = { full_name: "acme/one" } as AppEntry["github"];
  const known = { installed_version_raw: "1.0", github, sources: ["portable"] } as Partial<AppEntry>;
  const one = (extra: Partial<AppEntry> = {}) => app("one", "low", { ...known, ...extra });
  assert.equal(canPin(one()), true);
  assert.equal(canPin(one({ installed_version_raw: null })), false);
  assert.equal(canPin(one({ itself: true })), false);
  assert.equal(canChooseVersion(one()), true);
  assert.equal(canChooseVersion(one({ github: null })), false);
  assert.equal(canChooseVersion(one({ itself: true })), false);
  assert.equal(canChooseVersion(one({ system_package: { local: false } as AppEntry["system_package"] })), false);
  assert.equal(canChooseVersion(one({ system_package: { local: true } as AppEntry["system_package"] })), true);
  assert.equal(canDowngrade(one()), true);
  assert.equal(canDowngrade(one({ sources: ["registry"] })), false);
  assert.equal(canDowngrade(one({ sources: ["registry", "portable"] })), false);
});
