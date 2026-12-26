/**
 * @file updateRun.test.ts
 * @brief 업데이트 실행 조건과 진행 집계 시험(`npm test`, 예시 자료만 사용)
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import type { UpdatePlanItem, UpdateRunSummary } from "./types.ts";
import { adminContinuable, changesOthers, countAdmin, countAttention, finishedCounts, finishedTotal, requiredChecks, retryable, startBlock } from "./updateRun.ts";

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
  item(`app-${i}`, { is_recent: i >= 47, requires_admin: i < 31 }),
);

test("fifty apps with three just-released ones report one unchecked box", () => {
  assert.deepEqual(startBlock(fifty, false, []), { kind: "unchecked", count: 1 });
  assert.deepEqual(requiredChecks(fifty).map((c) => [c.check, c.items.length]), [["allow_recent", 3]]);
  assert.equal(startBlock(fifty, false, ["allow_recent"]), null);
  // 다른 확인란을 선택해도 풀리지 않는다.
  assert.deepEqual(startBlock(fifty, false, ["allow_protected"]), { kind: "unchecked", count: 1 });
});

test("every state that blocks the run has a reason", () => {
  assert.deepEqual(startBlock(fifty, true, ["allow_recent"]), { kind: "busy" });
  assert.deepEqual(startBlock([], false, []), { kind: "empty" });
  const blocked = [
    item("running", { running_processes: ["demo.exe"] }),
    item("reason", { blocked_reason: "x" }),
    item("pick", { needs_asset_selection: true }),
  ];
  assert.deepEqual(startBlock([...fifty, ...blocked], false, []), { kind: "blocked_items", count: 3 });
  const all = item("all", {
    is_recent: true,
    owner_changed: true,
    protected: true,
    asset_version_mismatch: true,
    selected_asset: { name: "demo.exe" } as UpdatePlanItem["selected_asset"],
    verification: { kind: "none" } as UpdatePlanItem["verification"],
  });
  assert.deepEqual(startBlock([all], false, []), { kind: "unchecked", count: 5 });
  assert.deepEqual(startBlock([all], false, ["allow_recent", "allow_unverified"]), { kind: "unchecked", count: 3 });
});

test("removing the current version first needs its own check", () => {
  const items = [
    item("removes", { upgrade_behavior: "uninstall_previous", needs_attention: true }),
    item("may-remove", { upgrade_behavior: "may_uninstall_previous" }),
    item("unknown", { upgrade_behavior: "unknown" }),
    item("denied", { upgrade_behavior: "deny", blocked_reason: "x" }),
  ];
  assert.deepEqual(
    requiredChecks(items).map((c) => [c.check, c.items.map((i) => i.app_id)]),
    [["allow_uninstall_previous", ["removes", "may-remove"]]],
  );
  assert.deepEqual(startBlock(items.slice(0, 3), false, []), { kind: "unchecked", count: 1 });
  assert.equal(startBlock(items.slice(0, 3), false, ["allow_uninstall_previous"]), null);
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
  assert.deepEqual(requiredChecks(ready, ["editor"]).map((c) => [c.check, c.items.map((i) => i.app_id)]), [["allow_system_changes", ["editor"]]]);
  assert.equal(startBlock(ready, false, ["allow_system_changes"], ["editor"]), null);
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
  assert.deepEqual(requiredChecks(items).map((c) => [c.check, c.items.length]), [["allow_driver_update", 1]]);
});
