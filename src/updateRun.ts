/**
 * @file updateRun.ts
 * @brief 업데이트 실행 조건과 진행 집계 규칙(화면과 시험이 함께 쓰는 순수 함수)
 */
import { impactOf, isSystemManager, removesPrevious } from "./selection.ts";
import type {
  HistoryRecord,
  Message,
  OutcomeCounts,
  StoredBackup,
  UpdateExecuteOptions,
  UpdateItemResult,
  UpdatePlan,
  UpdatePlanItem,
  UpdateRunSummary,
} from "./types.ts";

/**
 * 카드에 이미 적혀 있어 확인란을 두지 않는 확인. 실행하면 해당 항목이 있을 때 동의한 것으로 보낸다.
 * 핵심과 CLI는 그대로 각 옵션을 요구한다.
 */
const STATED_ON_CARD = {
  allow_recent: (i: UpdatePlanItem) => i.is_recent && !i.phased,
  allow_stop_services: (i: UpdatePlanItem) => !i.blocked_reason && (i.services?.length ?? 0) > 0,
  allow_locale_change: (i: UpdatePlanItem) => !i.blocked_reason && Boolean(i.locale_change),
};

/** 실행 옵션 이름이 곧 확인란의 이름이다. */
export type StartCheck = Exclude<keyof UpdateExecuteOptions, keyof typeof STATED_ON_CARD>;

export function isItemBlocked(item: UpdatePlanItem): boolean {
  return (
    Boolean(item.blocked_reason) ||
    item.running_processes.length > 0 ||
    item.needs_asset_selection
  );
}

const NEEDS_CHECK: [StartCheck, (item: UpdatePlanItem) => boolean][] = [
  ["allow_owner_change", (i) => i.owner_changed],
  ["allow_version_mismatch", (i) => !i.blocked_reason && Boolean(i.asset_version_mismatch)],
  ["allow_scope_change", (i) => !i.blocked_reason && Boolean(i.scope_warning)],
  [
    "allow_unverified",
    (i) => !i.blocked_reason && i.selected_asset !== null && i.verification.kind === "none",
  ],
  ["allow_protected", (i) => i.protected],
  ["allow_phased", (i) => !i.blocked_reason && Boolean(i.phased)],
  ["allow_uninstall_previous", (i) => !i.blocked_reason && removesPrevious(i.upgrade_behavior)],
  ["allow_driver_update", (i) => !i.blocked_reason && Boolean(i.driver)],
  ["allow_overwrite_modified", (i) => !i.blocked_reason && Boolean(i.modified_portable)],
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

export function executeOptions(items: readonly UpdatePlanItem[], checked: readonly StartCheck[]): UpdateExecuteOptions {
  return {
    allow_unverified: checked.includes("allow_unverified"),
    allow_owner_change: checked.includes("allow_owner_change"),
    allow_protected: checked.includes("allow_protected"),
    allow_recent: items.some(STATED_ON_CARD.allow_recent),
    allow_phased: checked.includes("allow_phased"),
    allow_version_mismatch: checked.includes("allow_version_mismatch"),
    allow_scope_change: checked.includes("allow_scope_change"),
    allow_uninstall_previous: checked.includes("allow_uninstall_previous"),
    allow_stop_services: items.some(STATED_ON_CARD.allow_stop_services),
    allow_driver_update: checked.includes("allow_driver_update"),
    allow_overwrite_modified: checked.includes("allow_overwrite_modified"),
    allow_locale_change: items.some(STATED_ON_CARD.allow_locale_change),
    allow_system_changes: checked.includes("allow_system_changes"),
  };
}

/** 되돌릴 수 없는 손실로 이어질 수 있어 눈에 띄게 표시하는 확인란 */
export const SEVERE_CHECKS: readonly StartCheck[] = [
  "allow_uninstall_previous",
  "allow_driver_update",
  "allow_overwrite_modified",
  "allow_system_changes",
];

/** 막힌 항목을 해결하는 방법으로 나눈다. 한 항목은 한 묶음에만 들어간다. */
export interface BlockGroups {
  /** 관리자 권한으로 이어서 할 수 있음 */
  admin: UpdatePlanItem[];
  /** 받을 파일을 골라야 함 */
  pick: UpdatePlanItem[];
  /** 앱에서 닫을 수 있음 */
  close: UpdatePlanItem[];
  /** 이번에는 제외해야 함 */
  other: UpdatePlanItem[];
}

export function blockGroups(items: readonly UpdatePlanItem[], adminIds: readonly string[]): BlockGroups {
  const groups: BlockGroups = { admin: [], pick: [], close: [], other: [] };
  items.filter(isItemBlocked).forEach((item) => {
    const kind = adminIds.includes(item.app_id)
      ? "admin"
      : item.blocked_reason
        ? "other"
        : item.needs_asset_selection
          ? "pick"
          : item.close_block
            ? "other"
            : "close";
    groups[kind].push(item);
  });
  return groups;
}

/** 이 백업들을 지우면 더는 되돌릴 수 없는 프로그램의 이름 */
export function lastBackups(backups: readonly StoredBackup[], ids: readonly string[]): string[] {
  const usable = backups.filter((b) => b.restorable && b.app_id);
  const kept = new Set(usable.filter((b) => !ids.includes(b.backup_id)).map((b) => b.app_id));
  return [...new Map(usable.filter((b) => !kept.has(b.app_id)).map((b) => [b.app_id, b.app_name])).values()];
}

/** npm · uv 도구는 파일이 아니라 설치 명령을 실행한다. */
export function isToolItem(item: Pick<UpdatePlanItem, "method">): boolean {
  return item.method === "npm" || item.method === "uv";
}

/** 카드에 경고로 표시하는 내용이 하나라도 있는지. 접힌 줄에 경고가 숨지 않게 하는 기준이다. */
const CARD_WARNINGS: ((item: UpdatePlanItem) => boolean)[] = [
  (i) => i.running_unknown === true,
  (i) => i.verification.kind === "none" && !isToolItem(i) && !isSystemManager(i.method),
  (i) => Boolean(i.upgrade_behavior) && i.upgrade_behavior !== "install",
  (i) => Boolean(i.both_scopes),
  (i) => (i.services?.length ?? 0) > 0,
  (i) => Boolean(i.driver) || Boolean(i.modified_portable) || Boolean(i.locale_change),
  (i) => Boolean(i.asset_version_warning) || Boolean(i.installer_format_warning) || Boolean(i.scope_warning),
  (i) => i.owner_changed || i.is_recent || Boolean(i.phased) || i.protected || Boolean(i.modified_warning),
];

/** 실행하기 전에 사용자가 봐야 할 것이 있는 항목. 위에 모아 펼친다. */
export function needsReview(item: UpdatePlanItem, shortIds: readonly string[], changingOthers: readonly string[]): boolean {
  return (
    isItemBlocked(item) ||
    impactOf(item) === "high" ||
    shortIds.includes(item.app_id) ||
    changingOthers.includes(item.app_id) ||
    CARD_WARNINGS.some((applies) => applies(item))
  );
}

/** 이보다 적으면 나누거나 접지 않는다. */
const FOLD_FROM = 3;

export function splitForReview(
  items: readonly UpdatePlanItem[],
  shortIds: readonly string[],
  changingOthers: readonly string[],
): { review: UpdatePlanItem[]; rest: UpdatePlanItem[]; folds: boolean } {
  const review = items.filter((i) => needsReview(i, shortIds, changingOthers));
  return { review, rest: items.filter((i) => !review.includes(i)), folds: items.length >= FOLD_FROM };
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

/** 관리자 권한이 없어 시작하지 않은 항목. 바뀐 것이 없으므로 실패와 나누어 표시한다. 시작한 항목에는 설치 상태가 있다. */
export function notStartedForAdmin(r: Pick<UpdateItemResult, "block_code" | "install_state">): boolean {
  return r.block_code === "admin_required" && !r.install_state;
}

/** 기록에는 막힌 이유의 코드가 없어 문장의 코드로 구분한다. CLI가 쓰는 `backup.rs`의 `ADMIN_REASONS`와 같아야 한다(`tests/product.rs`가 확인). */
const ADMIN_REASONS = [
  "winget_packaged_service_needs_admin",
  "admin_required_by_package",
  "admin_undeclared",
  "admin_unread_driver",
  "service_needs_admin",
  "tool_admin_required",
  "portable_admin_required",
  "winget_admin_required",
];

export function recordNotStartedForAdmin(r: Pick<HistoryRecord, "outcome" | "install_state" | "message_i18n">): boolean {
  return r.outcome === "failed" && !r.install_state && ADMIN_REASONS.includes(r.message_i18n?.code ?? "");
}

/** 멈춘 뒤 켜져 있지 않은 서비스. 새 버전에서 없어진 서비스는 켤 것이 없으므로 뺀다. */
export function stoppedServices(r: Pick<UpdateItemResult, "services">): NonNullable<UpdateItemResult["services"]> {
  return (r.services ?? []).filter((s) => s.restore === "not_started" || s.warning_i18n?.code === "service_missing");
}

export type RollbackState = "running" | "done";

/** 백업 ID마다 되돌리기의 진행 상태. 실패하면 지운다. */
export type Rollbacks = Record<string, RollbackState | undefined>;

export function rollbackOf(r: Pick<UpdateItemResult, "backup_id">, rollbacks: Rollbacks): RollbackState | undefined {
  return r.backup_id ? rollbacks[r.backup_id] : undefined;
}

/** 결과 창의 요약에 적는 개수. 완료와 실패는 0이어도 보여 주고 나머지는 있을 때만 보여 준다. 되돌린 항목은 따로 센다. */
export function resultCounts(run: Pick<UpdateRunSummary, "results" | "not_run">, rollbacks: Rollbacks = {}): [ResultKind, number][] {
  const undone = (r: UpdateItemResult) => rollbackOf(r, rollbacks) === "done";
  const count = (matches: (r: UpdateItemResult) => boolean) => run.results.filter((r) => !undone(r) && matches(r)).length;
  const all: [ResultKind, number][] = [
    ["succeeded", count((r) => r.outcome === "succeeded")],
    ["failed", count((r) => r.outcome === "failed" && !notStartedForAdmin(r))],
    ["reboot_required", count((r) => r.outcome === "reboot_required")],
    ["service_check", count((r) => stoppedServices(r).length > 0)],
    ["admin_required", count(notStartedForAdmin)],
    ["needs_verification", count((r) => r.outcome === "needs_verification")],
    ["user_cancelled", count((r) => r.outcome === "user_cancelled")],
    ["rolled_back", run.results.filter(undone).length],
    ["not_run", run.not_run?.length ?? 0],
  ];
  return all.filter(([kind, n]) => kind === "succeeded" || kind === "failed" || n > 0);
}

export type ResultKind =
  | keyof Omit<OutcomeCounts, "removed">
  | "service_check"
  | "admin_required"
  | "rolled_back"
  | "not_run";

/** 다시 할 수 있는 실패 항목. 삭제된 프로그램은 업데이트가 아니라 다시 설치해야 하고, 이 앱 자신은 다시 해도 막히므로 뺀다. */
export function retryable(run: Pick<UpdateRunSummary, "results">): string[] {
  return run.results
    .filter((r) => r.outcome === "failed" && r.install_state !== "removed" && r.block_code !== "own_app" && !notStartedForAdmin(r))
    .map((r) => r.app_id);
}

/** 삭제된 프로그램이 남긴 폴더. 다른 문장 안에 들어 있을 수 있다. */
export function leftoverFolder(next: Message | null | undefined): string | null {
  if (!next) return null;
  if (next.code === "next_reinstall_command_leftover") return String(next.params?.path ?? "") || null;
  return Object.values(next.params ?? {}).reduce<string | null>(
    (found, value) => found ?? (typeof value === "object" ? leftoverFolder(value) : null),
    null,
  );
}

/** 모든 항목이 관리자 권한을 기다리면 일반 권한 계획에서 실행할 것이 없으므로 관리자 권한 계획을 바로 확인받는다. */
export function adminOnly(linux: boolean, plan: Pick<UpdatePlan, "for_admin" | "running_as_admin" | "items">): boolean {
  return plan.items.length > 0 && adminContinuable(linux, plan, plan.items).length === plan.items.length;
}
