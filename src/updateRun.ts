/**
 * @file updateRun.ts
 * @brief 업데이트 실행 조건과 진행 집계 규칙(화면과 시험이 함께 쓰는 순수 함수)
 */
import { removesPrevious } from "./selection.ts";
import type { OutcomeCounts, UpdateExecuteOptions, UpdatePlan, UpdatePlanItem, UpdateRunSummary } from "./types.ts";

/** 실행 옵션 이름이 곧 확인란의 이름이다. */
export type StartCheck = keyof UpdateExecuteOptions;

export function isItemBlocked(item: UpdatePlanItem): boolean {
  return (
    Boolean(item.blocked_reason) ||
    item.running_processes.length > 0 ||
    item.needs_asset_selection
  );
}

const NEEDS_CHECK: [StartCheck, (item: UpdatePlanItem) => boolean][] = [
  ["allow_recent", (i) => i.is_recent],
  ["allow_owner_change", (i) => i.owner_changed],
  ["allow_version_mismatch", (i) => !i.blocked_reason && Boolean(i.asset_version_mismatch)],
  ["allow_scope_change", (i) => !i.blocked_reason && Boolean(i.scope_warning)],
  [
    "allow_unverified",
    (i) => !i.blocked_reason && i.selected_asset !== null && i.verification.kind === "none",
  ],
  ["allow_protected", (i) => i.protected],
  ["allow_uninstall_previous", (i) => !i.blocked_reason && removesPrevious(i.upgrade_behavior)],
  ["allow_stop_services", (i) => !i.blocked_reason && (i.services?.length ?? 0) > 0],
  ["allow_driver_update", (i) => !i.blocked_reason && Boolean(i.driver)],
  ["allow_overwrite_modified", (i) => !i.blocked_reason && Boolean(i.modified_portable)],
  ["allow_locale_change", (i) => !i.blocked_reason && Boolean(i.locale_change)],
];

/**
 * 고르지 않은 패키지까지 바꾸는 항목. apt는 계획의 모의 실행으로 미리 알고,
 * `.deb`는 파일을 받은 뒤에야 알 수 있어 그 이유로 실패한 항목(`failedIds`)을 다시 할 때 확인받는다.
 */
export function changesOthers(plan: Pick<UpdatePlan, "items" | "also_changed">, failedIds: readonly string[]): string[] {
  const aptChanges = (plan.also_changed?.length ?? 0) > 0;
  return plan.items
    .filter((i) => !i.blocked_reason && ((i.method === "apt" && aptChanges) || (i.method === "github_deb" && failedIds.includes(i.app_id))))
    .map((i) => i.app_id);
}

/** 사용자가 직접 선택해야 하는 확인란과 그 대상 */
export function requiredChecks(
  items: readonly UpdatePlanItem[],
  changingOthers: readonly string[] = [],
): { check: StartCheck; items: UpdatePlanItem[] }[] {
  const systemChanges = { check: "allow_system_changes" as const, items: items.filter((i) => changingOthers.includes(i.app_id)) };
  return [...NEEDS_CHECK.map(([check, applies]) => ({ check, items: items.filter(applies) })), systemChanges].filter(
    (c) => c.items.length > 0,
  );
}

/** 실행 단추를 누를 수 없는 이유. 먼저 해결해야 하는 것부터 하나만 돌려준다. */
export type StartBlock =
  | { kind: "busy" | "empty" }
  | { kind: "blocked_items" | "unchecked"; count: number };

export function startBlock(
  items: readonly UpdatePlanItem[],
  busy: boolean,
  checked: readonly StartCheck[],
  changingOthers: readonly string[] = [],
): StartBlock | null {
  if (busy) return { kind: "busy" };
  if (items.length === 0) return { kind: "empty" };
  const blocked = items.filter(isItemBlocked).length;
  if (blocked > 0) return { kind: "blocked_items", count: blocked };
  const unchecked = requiredChecks(items, changingOthers).filter((c) => !checked.includes(c.check)).length;
  return unchecked > 0 ? { kind: "unchecked", count: unchecked } : null;
}

/** 순서대로 먼저 실행하는, 클릭이나 권한 확인이 필요할 수 있는 항목의 수 */
export function countAttention(items: readonly UpdatePlanItem[]): number {
  return items.filter((i) => i.needs_attention).length;
}

export function countAdmin(items: readonly UpdatePlanItem[]): number {
  return items.filter((i) => i.requires_admin).length;
}

type CountedOutcome = Exclude<keyof OutcomeCounts, "removed">;

/** 진행 중에 표시할 결과별 개수. 완료와 실패는 0이어도 표시하고 나머지는 있을 때만 표시한다. */
export function finishedCounts(completed: OutcomeCounts): [CountedOutcome, number][] {
  const rows: [CountedOutcome, number][] = [
    ["succeeded", completed.succeeded],
    ["failed", completed.failed],
    ["reboot_required", completed.reboot_required],
    ["user_cancelled", completed.user_cancelled],
    ["needs_verification", completed.needs_verification],
  ];
  return rows.filter(([outcome, count]) => count > 0 || outcome === "succeeded" || outcome === "failed");
}

export function finishedTotal(completed: OutcomeCounts): number {
  return finishedCounts(completed).reduce((sum, [, count]) => sum + count, 0);
}

/** 관리자 권한으로 이어서 실행할 수 있는 항목. Linux에서는 앱을 관리자 권한으로 실행하지 않는다. 관리자 권한으로 판정한 계획에서 다시 막힌 것은 뺀다. */
export function adminContinuable(linux: boolean, plan: Pick<UpdatePlan, "for_admin" | "running_as_admin"> | null, items: readonly Pick<UpdatePlanItem, "app_id" | "block_code">[]): string[] {
  if (linux || plan?.for_admin || plan?.running_as_admin) return [];
  return [...new Set(items.filter((i) => i.block_code === "admin_required").map((i) => i.app_id))];
}

/** 다시 할 수 있는 실패 항목. 삭제된 프로그램은 업데이트가 아니라 다시 설치해야 하므로 뺀다. */
export function retryable(run: Pick<UpdateRunSummary, "results">): string[] {
  return run.results
    .filter((r) => r.outcome === "failed" && r.install_state !== "removed")
    .map((r) => r.app_id);
}
