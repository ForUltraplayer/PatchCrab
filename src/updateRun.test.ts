/**
 * @file updateRun.test.ts
 * @brief 업데이트 실행 조건과 진행 집계 시험(`npm test`, 예시 자료만 사용)
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { removesPrevious } from "./selection.ts";
import type { AppEntry, RunningProcess, UpdatePlanItem, UpdateProgressEvent, UpdateRunSummary } from "./types.ts";
import {
  adminContinuable,
  adminOnly,
  blockGroups,
  changesOthers,
  countAdmin,
  countAttention,
  downloadState,
  executeOptions,
  finishedCounts,
  finishedTotal,
  firstOpenCard,
  lastBackups,
  leftoverFolder,
  needsReview,
  nextCard,
  notStartedForAdmin,
  outOfView,
  PLAN_CARD,
  previousEntry,
  removalRows,
  recordNotStartedForAdmin,
  resultCounts,
  restarters,
  retryable,
  runControls,
  SEVERE_CHECKS,
  slowDownload,
  splitForReview,
  stageKey,
  startBlock,
  startBoxes,
  type StartCheck,
  stoppedServices,
  topCards,
  uncountedTools,
  unnamedServices,
} from "./updateRun.ts";

test("deleting backups names only the apps left without one", () => {
  const backup = (backup_id: string, app_id: string, restorable = true) => ({
    backup_id, app_id, app_name: app_id.toUpperCase(), version: "1.0", created_at: null, size_bytes: 1, restorable, leftover: false,
  });
  const list = [backup("a1", "a"), backup("a2", "a"), backup("b1", "b"), backup("c1", "c", false)];
  assert.deepEqual(lastBackups(list, ["a1", "b1", "c1"]), ["B"]);
  assert.deepEqual(lastBackups(list, ["a1", "a2"]), ["A"]);
  assert.deepEqual(lastBackups(list, []), []);
});

function item(id: string, extra: Partial<UpdatePlanItem> = {}): UpdatePlanItem {
  return {
    app_id: id,
    blocked_reason: null,
    running_processes: [],
    needs_asset_selection: false,
    is_recent: false,
    owner_changed: false,
    protected: false,
    requires_admin: false,
    selected_asset: null,
    verification: { kind: "checksum_file" },
    ...extra,
  } as UpdatePlanItem;
}

const fifty = Array.from({ length: 50 }, (_, i) =>
  item(`app-${i}`, { owner_changed: i >= 47, requires_admin: i < 31 }),
);

/** 화면의 확인란을 모두 선택한 값 */
const all = (items: UpdatePlanItem[], changingOthers: string[] = []) => startBoxes(items, changingOthers).map((b) => b.id);
const ids = (items: UpdatePlanItem[], changingOthers: string[] = []) => startBoxes(items, changingOthers).map((b) => [b.card, b.check]);

test("fifty apps with three changed owners report one unchecked box per app", () => {
  assert.deepEqual(startBlock(fifty, false, []), { kind: "unchecked", count: 3 });
  assert.deepEqual(ids(fifty), [47, 48, 49].map((i) => [`app-${i}`, "allow_owner_change"]));
  assert.equal(startBlock(fifty, false, all(fifty)), null);
  // 다른 확인란을 선택해도 풀리지 않는다.
  assert.deepEqual(startBlock(fifty, false, ["app-47|allow_protected"]), { kind: "unchecked", count: 3 });
});

test("every state that blocks the run has a reason", () => {
  assert.deepEqual(startBlock(fifty, true, all(fifty)), { kind: "busy" });
  assert.deepEqual(startBlock([], false, []), { kind: "empty" });
  const blocked = [
    item("running", { running_processes: ["demo.exe"] }),
    item("reason", { blocked_reason: "x" }),
    item("pick", { needs_asset_selection: true }),
  ];
  assert.deepEqual(startBlock([...fifty, ...blocked], false, []), { kind: "blocked_items", count: 3 });
  const every = item("every", {
    owner_changed: true,
    protected: true,
    asset_version_mismatch: true,
    selected_asset: { name: "demo.exe" } as UpdatePlanItem["selected_asset"],
    verification: { kind: "none" } as UpdatePlanItem["verification"],
  });
  assert.deepEqual(startBlock([every], false, []), { kind: "unchecked", count: 4 });
  assert.deepEqual(startBlock([every], false, ["every|allow_owner_change", "every|allow_unverified"]), { kind: "unchecked", count: 2 });
});

test("removing the current version first needs its own check", () => {
  const items = [
    item("removes", { upgrade_behavior: "uninstall_previous", needs_attention: true }),
    item("may-remove", { upgrade_behavior: "may_uninstall_previous" }),
    item("unknown", { upgrade_behavior: "unknown" }),
    item("denied", { upgrade_behavior: "deny", blocked_reason: "x" }),
  ];
  assert.deepEqual(ids(items), [["removes", "allow_uninstall_previous"], ["may-remove", "allow_uninstall_previous"]]);
  assert.deepEqual(startBlock(items.slice(0, 3), false, []), { kind: "unchecked", count: 2 });
  assert.equal(startBlock(items.slice(0, 3), false, all(items)), null);
  assert.equal(countAttention(items), 1);
});

test("counts apps that may need administrator rights", () => {
  assert.equal(countAdmin(fifty), 31);
});

test("always shows succeeded and failed, other outcomes only when present", () => {
  const none = { succeeded: 0, reboot_required: 0, user_cancelled: 0, needs_verification: 0, failed: 0 };
  assert.deepEqual(finishedCounts(none), [["succeeded", 0], ["failed", 0]]);
  const some = { ...none, succeeded: 12, failed: 1, user_cancelled: 2 };
  assert.deepEqual(finishedCounts(some), [["succeeded", 12], ["failed", 1], ["user_cancelled", 2]]);
  assert.equal(finishedTotal(some), 15);
});

test("only failed apps that are still installed can be retried", () => {
  const results = [
    { app_id: "a", outcome: "succeeded" },
    { app_id: "b", outcome: "failed", install_state: "kept" },
    { app_id: "c", outcome: "failed", install_state: "removed" },
    { app_id: "d", outcome: "needs_verification" },
    { app_id: "e", outcome: "failed" },
  ] as UpdateRunSummary["results"];
  assert.deepEqual(retryable({ results }), ["b", "e"]);
});

test("other packages changed by apt need their own check", () => {
  const items = [
    item("editor", { method: "apt" }),
    item("stuck", { method: "apt", blocked_reason: "x" }),
    item("viewer", { method: "flatpak" }),
    item("deb", { method: "github_deb" }),
  ];
  const changed = [{ name: "libsample", from: "1.0", to: null }];
  assert.deepEqual(changesOthers({ items }, []), []);
  assert.deepEqual(changesOthers({ items, also_changed: changed }, []), ["editor"]);
  // .deb는 파일을 받은 뒤에야 알 수 있어, 그 이유로 실패한 항목만 확인받는다.
  assert.deepEqual(changesOthers({ items }, ["deb", "viewer"]), ["deb"]);
  const ready = [items[0], items[3]];
  assert.deepEqual(startBlock(ready, false, [], ["editor"]), { kind: "unchecked", count: 1 });
  // apt의 것은 목록이 있는 계획 전체에 하나이다.
  assert.deepEqual(ids(ready, ["editor"]), [[PLAN_CARD, "allow_system_changes"]]);
  assert.equal(startBlock(ready, false, all(ready, ["editor"]), ["editor"]), null);
  const two = [items[0], item("viewer2", { method: "apt" })];
  assert.deepEqual(ids(two, ["editor", "viewer2"]), [[PLAN_CARD, "allow_system_changes"]]);
  // 목록이 없는 `.deb`는 그 카드에서 확인하며, apt의 확인란으로는 풀리지 않는다.
  assert.deepEqual(ids(ready, ["deb"]), [["deb", "allow_system_changes"]]);
  assert.deepEqual(ids(ready, ["editor", "deb"]), [[PLAN_CARD, "allow_system_changes"], ["deb", "allow_system_changes"]]);
  const listOnly = [all(ready, ["editor"])[0]];
  assert.deepEqual(startBlock(ready, false, listOnly, ["editor", "deb"]), { kind: "unchecked", count: 1 });
  // 보내는 동의도 프로그램마다 따로이다. 목록의 것은 그 목록의 apt에만, `.deb`의 것은 그 `.deb`에만 보낸다.
  const sent = (items: UpdatePlanItem[], checked: string[], changing: string[]) =>
    Object.entries(executeOptions(items, checked, changing)).filter(([, c]) => c.allow_system_changes).map(([id]) => id);
  assert.deepEqual(sent(ready, listOnly, ["editor", "deb"]), ["editor"]);
  assert.deepEqual(sent(ready, ["deb|allow_system_changes"], ["editor", "deb"]), ["deb"]);
  assert.deepEqual(sent(ready, all(ready, ["editor", "deb"]), ["editor", "deb"]), ["editor", "deb"]);
  // 처음 설치하는 `.deb`와 목록에 들지 않은 apt 항목에는 보내지 않는다.
  assert.deepEqual(sent([...two, items[3]], listOnly, ["editor"]), ["editor"]);
});

test("only items stopped for administrator rights continue as administrator", () => {
  const items = [
    { app_id: "driver", block_code: "admin_required" as const },
    { app_id: "plain", block_code: null },
    { app_id: "portable", block_code: "admin_context_prohibited" as const },
    { app_id: "driver", block_code: "admin_required" as const },
  ];
  assert.deepEqual(adminContinuable(false, {}, items), ["driver"]);
  assert.deepEqual(adminContinuable(true, {}, items), []);
  // 이미 관리자 권한으로 판정했는데 막힌 항목에는 같은 단추를 다시 보이지 않는다.
  assert.deepEqual(adminContinuable(false, { for_admin: true }, items), []);
  assert.deepEqual(adminContinuable(false, { running_as_admin: true }, items), []);
});

test("a driver update needs its own check", () => {
  const items = [item("a", { driver: true }), item("b", { driver: true, blocked_reason: "x" })];
  assert.deepEqual(ids(items), [["a", "allow_driver_update"]]);
});

/** 확인할 것이 없는 항목. 여기에 하나씩 더해 접히지 않는지 본다. */
const calm = (id: string, extra: Partial<UpdatePlanItem> = {}) =>
  item(id, { method: "winget", upgrade_behavior: "install", update_risk: { tier: "easy", reason: "", source: "auto" }, ...extra } as Partial<UpdatePlanItem>);

test("every warning a card can show keeps the card out of the folded list", () => {
  assert.equal(needsReview(calm("calm"), []), false);
  const warnings: Record<string, Partial<UpdatePlanItem>> = {
    blocked: { blocked_reason: "x" },
    pick: { needs_asset_selection: true },
    running: { running_processes: ["demo.exe"] },
    running_unknown: { running_unknown: true },
    unverified: { verification: { kind: "none" } } as Partial<UpdatePlanItem>,
    removes_first: { upgrade_behavior: "uninstall_previous" } as Partial<UpdatePlanItem>,
    behavior_unknown: { upgrade_behavior: "unknown" } as Partial<UpdatePlanItem>,
    both_scopes: { both_scopes: { machine: "1", user: "1" } } as unknown as Partial<UpdatePlanItem>,
    services: { services: [{ name: "demo" }] } as unknown as Partial<UpdatePlanItem>,
    driver: { driver: { name: "demo" } } as unknown as Partial<UpdatePlanItem>,
    modified_portable: { modified_portable: { path: "demo" } } as unknown as Partial<UpdatePlanItem>,
    locale: { locale_change: { from: "ko-KR", to: "en-US" } } as unknown as Partial<UpdatePlanItem>,
    asset_version: { asset_version_warning: "x" },
    installer_format: { installer_format_warning: "x" } as Partial<UpdatePlanItem>,
    scope: { scope_warning: "x" } as Partial<UpdatePlanItem>,
    owner: { owner_changed: true },
    recent: { is_recent: true },
    // 무시한 패키지도 나누어 배포 중일 수 있다.
    phased: { phased: true },
    protected: { protected: true },
    modified: { modified_warning: "x" } as Partial<UpdatePlanItem>,
    high: { update_risk: { tier: "when_needed", reason: "", source: "auto" } },
  };
  Object.entries(warnings).forEach(([name, extra]) => assert.equal(needsReview(calm(name, extra), []), true, name));
  // npm과 uv 도구라는 것만으로는 펼치지 않는다.
  assert.equal(needsReview(calm("npm", { method: "npm", verification: { kind: "none" } } as Partial<UpdatePlanItem>), []), false);
  assert.equal(needsReview(calm("short"), ["short"]), true);
  // 추가 확인란이 걸린 항목은 모두 위 묶음에 있다.
  Object.entries(warnings).forEach(([name, extra]) => {
    const one = calm(name, extra);
    startBoxes([one]).forEach((box) => assert.ok(needsReview(one, []), box.check));
  });
});

test("facts the card states need no box and are sent as accepted only for the items that state them", () => {
  const facts: Partial<UpdatePlanItem>[] = [
    { is_recent: true },
    { services: [{ name: "demo" }] } as unknown as Partial<UpdatePlanItem>,
    { locale_change: { installed: "ko-KR", new: "en-US" } },
  ];
  const sent = (items: UpdatePlanItem[]) => {
    const sentTo = executeOptions(items, []);
    return items.map(({ app_id }) => [sentTo[app_id].allow_recent, sentTo[app_id].allow_stop_services, sentTo[app_id].allow_locale_change]);
  };
  const items = facts.map((extra, i) => calm(`fact-${i}`, extra));
  assert.deepEqual(startBoxes(items), []);
  assert.equal(startBlock(items, false, []), null);
  assert.deepEqual(sent(items), [[true, false, false], [false, true, false], [false, false, true]]);
  assert.deepEqual(sent([calm("calm")]), [[false, false, false]]);
  // 막힌 항목은 실행하지 않으므로 그 서비스와 언어는 동의로 보내지 않는다.
  assert.deepEqual(sent(facts.slice(1).map((extra, i) => calm(`blocked-${i}`, { ...extra, blocked_reason: "x" }))), [[false, false, false], [false, false, false]]);
  const driver = [calm("driver", { driver: true })];
  assert.equal(executeOptions(driver, ["driver|allow_driver_update"]).driver.allow_driver_update, true);
  assert.equal(executeOptions(driver, []).driver.allow_driver_update, false);
  // 그 확인란이 없는 계획에는 남은 선택을 보내지 않는다.
  assert.ok(Object.values(executeOptions(items, ["driver|allow_driver_update"])).every((c) => !c.allow_driver_update));
});

test("a staged rollout needs its own box and is never accepted as a recent release", () => {
  const phased = calm("phased", { method: "apt", is_recent: true, phased: true });
  const recent = calm("recent", { is_recent: true });
  assert.deepEqual(ids([phased, recent]), [["phased", "allow_phased"]]);
  assert.deepEqual(startBlock([phased], false, []), { kind: "unchecked", count: 1 });
  assert.equal(needsReview(phased, []), true);
  const sent = (items: UpdatePlanItem[], checked: string[]) => {
    const sentTo = executeOptions(items, checked);
    return items.map(({ app_id }) => [sentTo[app_id].allow_recent, sentTo[app_id].allow_phased]);
  };
  assert.deepEqual(sent([phased, recent], ["phased|allow_phased"]), [[false, true], [true, false]]);
  assert.deepEqual(sent([phased, recent], []), [[false, false], [true, false]]);
  assert.deepEqual(startBoxes([calm("blocked", { is_recent: true, phased: true, blocked_reason: "x" })]), []);
});

test("every case that showed a warning now merged into a box still has that box", () => {
  const behaviors = ["install", "uninstall_previous", "may_uninstall_previous", "deny", "unknown"] as const;
  const cases = [null, "x"].flatMap((blocked_reason) =>
    behaviors.flatMap((upgrade_behavior) =>
      [false, true].flatMap((driver) =>
        [false, true].map((isProtected) => calm("one", { blocked_reason, upgrade_behavior, driver, protected: isProtected })))));
  cases.forEach((one) => {
    const boxes = startBoxes([one]).map((b) => b.check);
    // 왼쪽은 카드가 경고를 보이던 조건이다.
    const warnings = [
      [!one.blocked_reason && removesPrevious(one.upgrade_behavior), "allow_uninstall_previous"],
      [!one.blocked_reason && one.driver, "allow_driver_update"],
      [!one.blocked_reason && one.protected, "allow_protected"],
    ] as const;
    warnings.filter(([shown]) => shown).forEach(([, check]) => {
      assert.ok(boxes.includes(check), `${check} ${JSON.stringify(one)}`);
      // 확인란은 접힌 줄에 두지 않으므로 펼치는 묶음에 있어야 한다.
      assert.ok(needsReview(one, []), check);
    });
  });
});

test("the administrator plan is confirmed directly only when every item waits for administrator rights", () => {
  const plan = (codes: UpdatePlanItem["block_code"][], extra: { for_admin?: boolean; running_as_admin?: boolean } = {}) => ({
    for_admin: false,
    running_as_admin: false,
    items: codes.map((block_code, i) => item(`app-${i}`, { block_code })),
    ...extra,
  });
  assert.equal(adminOnly(false, plan(["admin_required"])), true);
  assert.equal(adminOnly(false, plan(["admin_required", "admin_required"])), true);
  assert.equal(adminOnly(false, plan(["admin_required", null])), false);
  assert.equal(adminOnly(false, plan([])), false);
  assert.equal(adminOnly(true, plan(["admin_required"])), false);
  assert.equal(adminOnly(false, plan(["admin_required"], { for_admin: true })), false);
  assert.equal(adminOnly(false, plan(["admin_required"], { running_as_admin: true })), false);
});

test("one or two apps stay open, three or more fold what needs no review", () => {
  const two = [calm("a"), calm("b", { is_recent: true })];
  assert.equal(splitForReview(two, [], []).folds, false);
  const three = splitForReview([...two, calm("c")], [], []);
  assert.deepEqual([three.folds, three.review.map((i) => i.app_id), three.rest.map((i) => i.app_id)], [true, ["b"], ["a", "c"]]);
});

test("a blocked item belongs to exactly one group", () => {
  const items = [
    calm("admin", { blocked_reason: "x", block_code: "admin_required" }),
    calm("admin-and-open", { blocked_reason: "x", block_code: "admin_required", running_processes: ["demo.exe"] }),
    calm("pick", { needs_asset_selection: true, running_processes: ["demo.exe"] }),
    calm("close", { running_processes: ["demo.exe"] }),
    calm("cannot-close", { running_processes: ["demo.exe"], close_block: { kind: "system" } } as unknown as Partial<UpdatePlanItem>),
    calm("denied", { blocked_reason: "x" }),
    calm("fine"),
  ];
  const groups = blockGroups(items, ["admin", "admin-and-open"]);
  assert.deepEqual(
    Object.values(groups).map((g) => g.map((i) => i.app_id)),
    [["admin", "admin-and-open"], ["pick"], ["close"], ["cannot-close", "denied"]],
  );
});

test("items that never started for lack of administrator rights are not failures", () => {
  const result = (app_id: string, extra: object) => ({ app_id, outcome: "failed", ...extra });
  const run = {
    results: [
      result("admin", { block_code: "admin_required" }),
      // 설치 상태가 있으면 시작한 뒤에 실패했다는 뜻이다.
      result("ran", { block_code: "admin_required", install_state: "unchanged" }),
      result("removed", { install_state: "removed" }),
      result("itself", { block_code: "own_app" }),
      result("failed", {}),
    ],
  } as unknown as UpdateRunSummary;
  assert.deepEqual(run.results.filter(notStartedForAdmin).map((r) => r.app_id), ["admin"]);
  assert.deepEqual(retryable(run), ["ran", "failed"]);
  const record = (extra: object) => ({ outcome: "failed", install_state: null, message_i18n: { code: "admin_undeclared" }, ...extra }) as unknown as Parameters<typeof recordNotStartedForAdmin>[0];
  assert.equal(recordNotStartedForAdmin(record({})), true);
  assert.equal(recordNotStartedForAdmin(record({ install_state: "unchanged" })), false);
  assert.equal(recordNotStartedForAdmin(record({ message_i18n: { code: "hash_mismatch" } })), false);
});

test("the result summary splits what is not a plain success or failure", () => {
  const result = (outcome: string, extra: object = {}) => ({ outcome, ...extra });
  const run = {
    results: [
      result("succeeded"),
      result("succeeded", { services: [{ name: "off", restore: "not_started" }] }),
      result("failed", { block_code: "admin_required" }),
      result("failed"),
      result("reboot_required"),
    ],
    not_run: [{ app_id: "a", app_name: "a", reason: "stopped" }],
  } as unknown as UpdateRunSummary;
  assert.deepEqual(resultCounts(run), [
    ["succeeded", 2],
    ["failed", 1],
    ["reboot_required", 1],
    ["service_check", 1],
    ["admin_required", 1],
    ["not_run", 1],
  ]);
  assert.deepEqual(resultCounts({ results: [] }), [["succeeded", 0], ["failed", 0]]);
  // 되돌린 항목은 완료로 세지 않고, 되돌리는 중인 항목은 아직 완료로 센다.
  const undoable = { results: [result("succeeded", { backup_id: "b1" }), result("succeeded", { backup_id: "b2" })] } as unknown as UpdateRunSummary;
  assert.deepEqual(resultCounts(undoable, { b1: "done", b2: "running" }), [["succeeded", 1], ["failed", 0], ["rolled_back", 1]]);
});

test("a service that is off or missing asks for a check", () => {
  const services = [
    { name: "on", display_name: "on", restore: "running" },
    { name: "off", display_name: "off", restore: "not_started" },
    { name: "renamed", display_name: "renamed", restore: "gone", renamed_to: "new" },
    { name: "missing", display_name: "missing", restore: "gone", warning_i18n: { code: "service_missing" } },
  ] as Parameters<typeof stoppedServices>[0]["services"];
  assert.deepEqual(stoppedServices({ services }).map((s) => s.name), ["off", "missing"]);
  assert.deepEqual(stoppedServices({}), []);
});

test("the leftover folder is found even inside another sentence", () => {
  const inner = { code: "next_reinstall_command_leftover", params: { path: "C:\\Demo", command: "winget install Demo" } };
  assert.equal(leftoverFolder(inner), "C:\\Demo");
  assert.equal(leftoverFolder({ code: "next_with_warning", params: { next: inner, count: 1 } }), "C:\\Demo");
  assert.equal(leftoverFolder({ code: "next_reinstall" }), null);
  assert.equal(leftoverFolder(null), null);
});

const owner = (id: string, extra: Partial<UpdatePlanItem> = {}) => calm(id, { owner_changed: true, ...extra });

test("ticking one app never satisfies the same check on another app", () => {
  const items = [owner("a"), owner("b")];
  assert.deepEqual(startBlock(items, false, ["a|allow_owner_change"]), { kind: "unchecked", count: 1 });
  const sent = (checked: string[]) => Object.values(executeOptions(items, checked)).map((c) => c.allow_owner_change);
  assert.deepEqual(sent(["a|allow_owner_change"]), [true, false]);
  assert.deepEqual(sent(all(items)), [true, true]);
  // 제외한 프로그램의 확인란은 사라진다.
  assert.deepEqual(ids([items[1]]), [["b", "allow_owner_change"]]);
  assert.equal(startBlock([items[1]], false, ["b|allow_owner_change"]), null);
});

test("each box sends its own option for its own app and nothing else", () => {
  const extras: [StartCheck, Partial<UpdatePlanItem>][] = [
    ["allow_unverified", { selected_asset: {}, verification: { kind: "none" } } as Partial<UpdatePlanItem>],
    ["allow_owner_change", { owner_changed: true }],
    ["allow_protected", { protected: true }],
    ["allow_phased", { phased: true }],
    ["allow_version_mismatch", { asset_version_mismatch: true }],
    ["allow_scope_change", { scope_warning: "x" }],
    ["allow_uninstall_previous", { upgrade_behavior: "uninstall_previous" }],
    ["allow_driver_update", { driver: true }],
    ["allow_overwrite_modified", { modified_portable: { file: "demo.exe" } } as Partial<UpdatePlanItem>],
    ["allow_downgrade", { switch: { downgrade: true, cautions: [] } } as unknown as Partial<UpdatePlanItem>],
  ];
  extras.forEach(([check, extra]) => {
    const sentTo = executeOptions([calm("a", extra), calm("b", extra)], [`a|${check}`]);
    const granted = Object.entries(sentTo).flatMap(([id, c]) => Object.entries(c).filter(([, on]) => on).map(([name]) => `${id}|${name}`));
    assert.deepEqual(granted, [`a|${check}`]);
  });
});

test("the run stays disabled until every box of every app is ticked", () => {
  const items = [owner("a", { protected: true }), owner("b", { driver: true }), calm("c")];
  const every = all(items);
  assert.equal(every.length, 4);
  every.forEach((missing) =>
    assert.deepEqual(startBlock(items, false, every.filter((id) => id !== missing)), { kind: "unchecked", count: 1 }, missing));
  assert.equal(startBlock(items, false, every), null);
});

test("the checks of one app stay together with the severe ones first", () => {
  const items = [owner("a", { protected: true, driver: true, upgrade_behavior: "uninstall_previous" })];
  const checks = startBoxes(items).map((b) => b.check);
  assert.deepEqual(checks, ["allow_uninstall_previous", "allow_driver_update", "allow_owner_change", "allow_protected"]);
  assert.deepEqual(checks.map((c) => SEVERE_CHECKS.includes(c)), [true, true, false, false]);
});

test("apps to act on come first, then warnings, then the rest, also with one or two apps", () => {
  const items = [
    calm("calm"),
    calm("warn", { is_recent: true }),
    owner("box"),
    calm("running", { running_processes: ["demo.exe"] }),
    calm("pick", { needs_asset_selection: true }),
    calm("blocked", { blocked_reason: "x" }),
    owner("box2"),
  ];
  const order = (list: UpdatePlanItem[]) => {
    const { act, review, rest } = splitForReview(list, [], []);
    return [act, review, rest].map((group) => group.map((i) => i.app_id));
  };
  assert.deepEqual(order(items), [["blocked", "pick", "running", "box", "box2"], ["warn"], ["calm"]]);
  assert.deepEqual(topCards(items, []), ["blocked", "pick", "running", "box", "box2"]);
  assert.deepEqual(order([items[0], items[2]]), [["box"], [], ["calm"]]);
  // 확인란의 선택은 순서를 정하는 데 쓰지 않는다.
  assert.deepEqual(order(items), order(items));
});

test("focus moves to the next app only after the last box of a card is ticked", () => {
  const items = [owner("a", { protected: true }), calm("warn", { is_recent: true }), owner("b"), owner("c")];
  const [first, second] = startBoxes(items);
  const move = (box: typeof first, checked: string[]) => nextCard(box, items, [], checked);
  assert.equal(move(first, [first.id]), null);
  assert.equal(move(second, [first.id, second.id]), "b");
  // 선택을 풀면 옮기지 않는다.
  assert.equal(move(second, [first.id]), null);
  // 뒤에 남은 것이 없으면 앞에서 찾고, 이미 끝난 카드는 건너뛴다.
  const [, , b, c] = startBoxes(items);
  assert.equal(move(c, [c.id]), "a");
  assert.equal(move(c, [first.id, second.id, c.id]), "b");
  assert.equal(move(b, [first.id, second.id, b.id]), "c");
});

test("apps that are blocked, running or waiting for a file still need action", () => {
  const items = [owner("a"), calm("blocked", { blocked_reason: "x" })];
  const [a] = startBoxes(items);
  assert.equal(nextCard(a, items, [], [a.id]), "blocked");
});

test("the plan-wide box is one of the places to move from and to", () => {
  const items = [calm("editor", { method: "apt" }), owner("a")];
  const [plan, a] = startBoxes(items, ["editor"]);
  assert.equal(nextCard(plan, items, ["editor"], [plan.id]), "a");
  assert.equal(nextCard(a, items, ["editor"], [a.id]), PLAN_CARD);
});

test("focus goes only to a card, and nowhere when nothing is left", () => {
  const items = [owner("a"), owner("b", { protected: true })];
  const boxes = startBoxes(items);
  const every = boxes.map((b) => b.id);
  boxes.forEach((box) => {
    assert.equal(nextCard(box, items, [], every), null);
    const next = nextCard(box, items, [], [box.id]);
    assert.ok(next === null || items.some((i) => i.app_id === next), String(next));
  });
});

test("apt apps without their own warning stay out of the warning group when other packages change", () => {
  const items = [calm("editor", { method: "apt" }), calm("warn", { method: "apt", is_recent: true }), calm("viewer")];
  const { review, rest } = splitForReview(items, [], ["editor", "warn"]);
  assert.deepEqual([review.map((i) => i.app_id), rest.map((i) => i.app_id)], [["warn"], ["editor", "viewer"]]);
});

test("the plan-wide box comes after the cards whose solving would clear the ticks", () => {
  const items = [
    calm("editor", { method: "apt" }),
    owner("a"),
    owner("running", { running_processes: ["demo.exe"] }),
    calm("pick", { needs_asset_selection: true }),
    calm("blocked", { blocked_reason: "x" }),
  ];
  assert.deepEqual(topCards(items, ["editor"]), ["blocked", "pick", "running", PLAN_CARD, "a"]);
  const three = [calm("editor", { method: "apt" }), owner("a"), owner("running", { running_processes: ["demo.exe"] })];
  const running = startBoxes(three, ["editor"]).find((b) => b.card === "running")!;
  assert.equal(nextCard(running, three, ["editor"], [running.id]), PLAN_CARD);
});

test("a card that is blocked or waits for a file has no boxes until that is solved", () => {
  const cases = [
    owner("blocked", { blocked_reason: "x", protected: true }),
    owner("pick", { needs_asset_selection: true }),
    owner("shared", { running_processes: ["demo.exe"], close_block: "shared_runtime" }),
  ];
  assert.deepEqual(startBoxes(cases), []);
  assert.deepEqual(ids([owner("closable", { running_processes: ["demo.exe"] })]), [["closable", "allow_owner_change"]]);
  assert.deepEqual(ids(cases.map((i) => owner(i.app_id))).map(([card]) => card), ["blocked", "pick", "shared"]);
});

test("cards of apps that cannot be closed are in the order of the banners", () => {
  const items = [
    calm("close", { running_processes: ["demo.exe"] }),
    calm("pick", { needs_asset_selection: true }),
    calm("shared", { running_processes: ["demo.exe"], close_block: "shared_runtime" }),
    calm("denied", { blocked_reason: "x" }),
  ];
  const { other, pick, close } = blockGroups(items, []);
  assert.deepEqual(topCards(items, []), [...other, ...pick, ...close].map((i) => i.app_id));
  assert.deepEqual(topCards(items, []), ["shared", "denied", "pick", "close"]);
});

test("the footer jumps to the first card with an open box in screen order", () => {
  const items = [calm("editor", { method: "apt" }), owner("a"), owner("running", { running_processes: ["demo.exe"] })];
  assert.equal(firstOpenCard(items, ["editor"], []), "running");
  assert.equal(firstOpenCard(items, ["editor"], ["running|allow_owner_change"]), PLAN_CARD);
  assert.equal(firstOpenCard(items, ["editor"], all(items, ["editor"])), null);
});

test("a card that is already fully visible is not scrolled", () => {
  const view = { top: 100, bottom: 700 };
  assert.equal(outOfView({ top: 120, bottom: 500 }, view), false);
  assert.equal(outOfView({ top: 100, bottom: 700 }, view), false);
  assert.equal(outOfView({ top: 80, bottom: 500 }, view), true);
  assert.equal(outOfView({ top: 400, bottom: 900 }, view), true);
  assert.equal(outOfView({ top: 120, bottom: 900 }, view), true);
});

function progress(extra: Partial<UpdateProgressEvent> = {}): UpdateProgressEvent {
  return { stage: "download", item_index: 1, item_total: 2, cancellable: true, downloaded_bytes: 10, total_bytes: 40, run_downloaded_bytes: 30, run_total_bytes: 100, ...extra } as UpdateProgressEvent;
}

test("a failure that must not be retried is left out of the retry list", () => {
  const failed = (app_id: string, extra: object = {}) => ({ app_id, outcome: "failed", ...extra });
  const results = [failed("plain"), failed("blocked", { retry_recommended: false }), failed("asked", { retry_recommended: true })] as unknown as UpdateRunSummary["results"];
  assert.deepEqual(retryable({ results }), ["plain", "asked"]);
});

test("every stage has a label, the winget preparation included", () => {
  assert.equal(stageKey("prepare"), "stage.prepare");
  assert.equal(stageKey("download"), "stage.download");
  assert.equal(stageKey("something_new"), "update.stage_other");
});

test("the bar and the amounts left are drawn only from known sizes", () => {
  assert.deepEqual(downloadState(progress()), {
    bar: { value: 10, max: 40 },
    item: { done: 10, total: 40, left: 30 },
    run: { done: 30, total: 100, left: 70 },
  });
  const unknown = downloadState(progress({ total_bytes: null }));
  assert.equal(unknown.bar, null);
  assert.deepEqual(unknown.item, { done: 10, total: null, left: null });
  assert.equal(downloadState(progress({ total_bytes: null, downloaded_bytes: 0 })).item, null);
  assert.deepEqual(downloadState(progress({ run_total_incomplete: true })).run, { done: 30, total: 100, left: null });
  const applying = downloadState(progress({ stage: "apply" }));
  assert.deepEqual([applying.bar, applying.item], [null, null]);
  assert.equal(downloadState(progress({ run_total_bytes: 0 })).run, null);
  assert.equal(downloadState(null).run, null);
});

test("the WinINet tip is shown only when the backend suggests it", () => {
  assert.equal(slowDownload(progress()), null);
  assert.equal(slowDownload(progress({ download_slow: true, downloader_hint: null }))?.tip, false);
  assert.equal(slowDownload(progress({ download_slow: true, downloader_hint: "wininet" }))?.tip, true);
});

test("a winget download can be canceled and an install only stops after it", () => {
  const only = (cancel: boolean, stopAfter: boolean, notCancellable = false) => ({ cancel, stopAfter, notCancellable });
  assert.deepEqual(runControls(progress(), false), only(true, true));
  assert.deepEqual(runControls(progress({ stage: "apply", cancellable: false }), false), only(false, true, true));
  assert.deepEqual(runControls(progress({ stage: "apply", cancellable: false, item_index: 2 }), false), only(false, false, true));
  assert.deepEqual(runControls(progress({ stage: "verify", cancellable: false }), false), only(false, true, true));
  // 적용을 시작하기 전에는 "적용 중"이라고 적지 않는다.
  assert.deepEqual(runControls(progress({ stage: "prepare", cancellable: false }), false), only(false, true));
  assert.deepEqual(runControls(progress({ stage: "preflight", cancellable: false }), false), only(false, true));
  assert.deepEqual(runControls(progress({ stage: "refresh", cancellable: false }), false), only(false, false));
  assert.deepEqual(runControls(progress(), true), only(true, false));
  assert.deepEqual(runControls(null, false), only(false, false));
});

test("the run total names the tools it leaves out", () => {
  assert.equal(uncountedTools([item("a", { method: "winget" }), item("b", { method: "npm" }), item("c", { method: "npm" }), item("d", { method: "uv" })]), "npm, uv");
  assert.equal(uncountedTools([item("a", { method: "github_portable" })]), "");
});

const process = (name: string, extra: Partial<RunningProcess> = {}) => ({ pid: 1, started_at: null, name, path: name, ...extra }) as RunningProcess;

test("processes that closing windows cannot end name what to stop", () => {
  assert.deepEqual(restarters([process("plain.exe", { parent_name: "shell.exe" })]), { parents: "", services: "" });
  const found = restarters([
    process("vm.exe", { is_service: true, service_name: "vm", service_display_name: "Sample VM Service" }),
    process("vm2.exe", { is_service: true, service_name: "vm", service_display_name: "Sample VM Service" }),
    process("bare.exe", { is_service: true, service_name: "baresvc", service_display_name: null }),
    process("helper.exe", { respawned: true, parent_name: "Sample Desktop" }),
  ]);
  assert.deepEqual(found, { parents: "Sample Desktop", services: "Sample VM Service, baresvc" });
});

test("a result names the service only when its own message does not", () => {
  const blocking_processes = [process("vm.exe", { is_service: true, service_display_name: "Sample VM Service" })];
  assert.equal(unnamedServices({ blocking_processes, reason_i18n: { code: "result_service_process_running" } }), "");
  assert.equal(unnamedServices({ blocking_processes, reason_i18n: { code: "result_process_reopened" } }), "Sample VM Service");
  assert.equal(unnamedServices({ reason_i18n: null }), "");
});

test("only a remaining old entry that is still listed can be uninstalled", () => {
  const apps = [{ id: "old" }] as AppEntry[];
  const separate = { name: "New", version: "2", identifier: "x", package_id: "Sample.New", previous_remains: true };
  assert.equal(previousEntry({ app_id: "old", separate_install: separate }, apps)?.id, "old");
  assert.equal(previousEntry({ app_id: "old", separate_install: { ...separate, previous_remains: false } }, apps), null);
  assert.equal(previousEntry({ app_id: "gone", separate_install: separate }, apps), null);
  assert.equal(previousEntry({ app_id: "old" }, apps), null);
});

test("removing the old version is not repeated on a card", () => {
  const risk = { tier: "when_needed", reason: "", reason_i18n: { code: "risk_removes_first" }, source: "auto" } as UpdatePlanItem["update_risk"];
  const removes = item("a", { upgrade_behavior: "uninstall_previous", update_risk: risk });
  assert.deepEqual(removalRows(removes, startBoxes([removes], [])), { riskReason: false, behavior: false });
  const blocked = { ...removes, blocked_reason: "x" };
  assert.deepEqual(removalRows(blocked, startBoxes([blocked], [])), { riskReason: false, behavior: true });
  const may = item("b", { upgrade_behavior: "may_uninstall_previous", update_risk: risk });
  assert.deepEqual(removalRows(may, startBoxes([may], [])), { riskReason: false, behavior: true });
  const plain = item("c", { upgrade_behavior: "install", update_risk: risk });
  assert.deepEqual(removalRows(plain, []), { riskReason: true, behavior: true });
});

test("switching to a newer version needs no downgrade box, and its cautions are not folded away", () => {
  const to = (downgrade: boolean, cautions: unknown[]) => calm("a", { switch: { downgrade, cautions } } as unknown as Partial<UpdatePlanItem>);
  assert.deepEqual(startBoxes([to(false, [])]), []);
  assert.equal(needsReview(to(false, []), []), false);
  assert.equal(needsReview(to(false, [{ code: "prerelease" }]), []), true);
  assert.equal(needsReview(calm("a", { repo_warning: "x" }), []), true);
});
