/**
 * @file updateRun.ts
 * @brief 업데이트 실행 조건과 진행 집계 규칙(화면과 시험이 함께 쓰는 순수 함수)
 */
import { impactOf, isSystemManager, removesPrevious } from "./selection.ts";
import type {
  AppEntry,
  HistoryRecord,
  ItemConsent,
  Message,
  OutcomeCounts,
  RunningProcess,
  StoredBackup,
  UpdateExecuteOptions,
  UpdateItemResult,
  UpdatePlan,
  UpdatePlanItem,
  UpdateProgressEvent,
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
export type StartCheck = Exclude<keyof ItemConsent, keyof typeof STATED_ON_CARD>;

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
  ["allow_downgrade", (i) => !i.blocked_reason && Boolean(i.switch?.downgrade)],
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

/** 확인란 하나. `card`는 확인란이 놓이는 카드의 프로그램 ID이고, 계획 전체의 확인은 `PLAN_CARD`이다. */
export interface StartBox {
  id: string;
  card: string;
  check: StartCheck;
}

/** 함께 바뀌는 패키지 목록과 그 확인란이 놓이는 자리. 프로그램 ID는 비어 있지 않다. */
export const PLAN_CARD = "";

/** 업데이트할 수 없거나 파일을 골라야 하는 항목은 풀리면 계획이 바뀌므로, 그때까지 확인란을 두지 않는다. */
function takesNoBox(item: UpdatePlanItem): boolean {
  const { other, pick } = blockGroups([item], []);
  return other.length + pick.length > 0;
}

/**
 * 사용자가 직접 선택해야 하는 확인란. 프로그램마다 따로이고, 한 프로그램 안에서는 되돌리기 어려운 것이 앞이다.
 * apt가 함께 바꾸는 패키지는 계획 전체의 목록이라 확인란도 하나이고, 목록이 없는 `.deb`는 그 카드에 둔다.
 */
export function startBoxes(items: readonly UpdatePlanItem[], changingOthers: readonly string[] = []): StartBox[] {
  const box = (card: string, check: StartCheck): StartBox => ({ id: `${card}|${check}`, card, check });
  const planWide = items.some((i) => i.method === "apt" && changingOthers.includes(i.app_id));
  return [
    ...(planWide ? [box(PLAN_CARD, "allow_system_changes")] : []),
    ...items.filter((item) => !takesNoBox(item)).flatMap((item) =>
      [
        ...NEEDS_CHECK.filter(([, applies]) => applies(item)).map(([check]) => check),
        ...(item.method !== "apt" && changingOthers.includes(item.app_id) ? ["allow_system_changes" as const] : []),
      ]
        .sort((a, b) => Number(SEVERE_CHECKS.includes(b)) - Number(SEVERE_CHECKS.includes(a)))
        .map((check) => box(item.app_id, check)),
    ),
  ];
}

/** 확인은 받은 카드의 프로그램에만 보낸다. apt의 목록에서 받은 것은 그 목록의 apt 항목에만 보낸다. */
export function executeOptions(
  items: readonly UpdatePlanItem[],
  checked: readonly string[],
  changingOthers: readonly string[] = [],
): UpdateExecuteOptions {
  const ticked = startBoxes(items, changingOthers).filter((b) => checked.includes(b.id));
  const consent = (item: UpdatePlanItem): ItemConsent => {
    const accepted = (check: StartCheck, card = item.app_id) => ticked.some((b) => b.card === card && b.check === check);
    const listed = item.method === "apt" && changingOthers.includes(item.app_id);
    return {
      allow_unverified: accepted("allow_unverified"),
      allow_owner_change: accepted("allow_owner_change"),
      allow_protected: accepted("allow_protected"),
      allow_recent: STATED_ON_CARD.allow_recent(item),
      allow_phased: accepted("allow_phased"),
      allow_version_mismatch: accepted("allow_version_mismatch"),
      allow_scope_change: accepted("allow_scope_change"),
      allow_uninstall_previous: accepted("allow_uninstall_previous"),
      allow_stop_services: STATED_ON_CARD.allow_stop_services(item),
      allow_driver_update: accepted("allow_driver_update"),
      allow_overwrite_modified: accepted("allow_overwrite_modified"),
      allow_locale_change: STATED_ON_CARD.allow_locale_change(item),
      allow_system_changes: accepted("allow_system_changes", listed ? PLAN_CARD : item.app_id),
      allow_downgrade: accepted("allow_downgrade"),
    };
  };
  return Object.fromEntries(items.map((item) => [item.app_id, consent(item)]));
}

/** 되돌릴 수 없는 손실로 이어질 수 있어 눈에 띄게 표시하는 확인란 */
export const SEVERE_CHECKS: readonly StartCheck[] = [
  "allow_uninstall_previous",
  "allow_driver_update",
  "allow_overwrite_modified",
  "allow_system_changes",
  "allow_downgrade",
];

/** 막힌 항목을 해결하는 방법으로 나눈다. 한 항목은 한 묶음에만 들어간다. */
export interface BlockGroups {
  /** 관리자 권한으로 이어서 할 수 있음 */
  admin: UpdatePlanItem[];
  /** 배포 파일을 골라야 함 */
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
  (i) => Boolean(i.repo_warning) || (i.switch?.cautions?.length ?? 0) > 0,
  (i) => i.owner_changed || i.is_recent || Boolean(i.phased) || i.protected || Boolean(i.modified_warning),
];

/** 실행하기 전에 사용자가 봐야 할 것이 있는 항목. 접지 않는다. */
export function needsReview(item: UpdatePlanItem, shortIds: readonly string[]): boolean {
  return (
    isItemBlocked(item) ||
    impactOf(item) === "high" ||
    shortIds.includes(item.app_id) ||
    CARD_WARNINGS.some((applies) => applies(item))
  );
}

/**
 * `업데이트 전 확인` 묶음의 카드 순서. 배너와 같은 순서의 업데이트 불가 · 파일 선택 · 프로그램 닫기, 계획 전체의 확인, 확인란이 있는 카드이다.
 * 앞의 셋을 풀면 계획이 바뀌어 선택이 해제되므로 계획 전체의 확인은 그 뒤에 둔다. 확인란의 선택과는 무관하다.
 */
export function topCards(items: readonly UpdatePlanItem[], changingOthers: readonly string[]): string[] {
  const boxed = new Set(startBoxes(items, changingOthers).map((b) => b.card));
  const { other, pick, close } = blockGroups(items, []);
  return [
    ...[...other, ...pick, ...close].map((i) => i.app_id),
    ...(boxed.has(PLAN_CARD) ? [PLAN_CARD] : []),
    ...items.filter((i) => !isItemBlocked(i) && boxed.has(i.app_id)).map((i) => i.app_id),
  ];
}

/** 이보다 적으면 접지 않는다. */
const FOLD_FROM = 3;

/** `act`는 손대야 하는 것, `review`는 경고만 있는 것, `rest`는 나머지이다. */
export function splitForReview(
  items: readonly UpdatePlanItem[],
  shortIds: readonly string[],
  changingOthers: readonly string[],
): { act: UpdatePlanItem[]; review: UpdatePlanItem[]; rest: UpdatePlanItem[]; folds: boolean } {
  const act = topCards(items, changingOthers).flatMap((card) => items.filter((i) => i.app_id === card));
  const others = items.filter((i) => !act.includes(i));
  const review = others.filter((i) => needsReview(i, shortIds));
  return { act, review, rest: others.filter((i) => !review.includes(i)), folds: items.length >= FOLD_FROM };
}

/** 화면 순서에서 확인란이 남은 첫 카드. 없으면 null이다. */
export function firstOpenCard(
  items: readonly UpdatePlanItem[],
  changingOthers: readonly string[],
  checked: readonly string[],
): string | null {
  const open = new Set(startBoxes(items, changingOthers).filter((b) => !checked.includes(b.id)).map((b) => b.card));
  return topCards(items, changingOthers).find((card) => open.has(card)) ?? null;
}

/**
 * 확인란 `box`를 누른 뒤 옮겨 갈 카드. 선택을 풀었거나 그 카드에 확인란이 남았거나 더 할 것이 없으면 null이다.
 * 화면에서 뒤에 있는 카드를 먼저 찾고, 없으면 앞에서 찾는다.
 */
export function nextCard(
  box: StartBox,
  items: readonly UpdatePlanItem[],
  changingOthers: readonly string[],
  checked: readonly string[],
): string | null {
  const boxes = startBoxes(items, changingOthers);
  const unchecked = (card: string) => boxes.some((b) => b.card === card && !checked.includes(b.id));
  if (unchecked(box.card)) return null;
  const order = topCards(items, changingOthers);
  const at = order.indexOf(box.card);
  return (
    [...order.slice(at + 1), ...order.slice(0, at)].find(
      (card) => unchecked(card) || items.some((i) => i.app_id === card && isItemBlocked(i)),
    ) ?? null
  );
}

/** 카드가 본문에서 잘려 보이는지. 다 보이는 카드로 갈 때는 스크롤하지 않는다. */
export function outOfView(card: { top: number; bottom: number }, view: { top: number; bottom: number }): boolean {
  return card.top < view.top || card.bottom > view.bottom;
}

/** 실행 단추를 누를 수 없는 이유. 먼저 해결해야 하는 것부터 하나만 돌려준다. */
export type StartBlock =
  | { kind: "busy" | "empty" }
  | { kind: "blocked_items" | "unchecked"; count: number };

export function startBlock(
  items: readonly UpdatePlanItem[],
  busy: boolean,
  checked: readonly string[],
  changingOthers: readonly string[] = [],
): StartBlock | null {
  if (busy) return { kind: "busy" };
  if (items.length === 0) return { kind: "empty" };
  const blocked = items.filter(isItemBlocked).length;
  if (blocked > 0) return { kind: "blocked_items", count: blocked };
  const unchecked = startBoxes(items, changingOthers).filter((b) => !checked.includes(b.id)).length;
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

/** 다시 할 수 있는 실패 항목. 삭제된 프로그램은 업데이트가 아니라 다시 설치해야 하고, 이 앱 자신과 백신이 막은 항목은 다시 해도 막히므로 뺀다. */
export function retryable(run: Pick<UpdateRunSummary, "results">): string[] {
  return run.results
    .filter((r) => r.outcome === "failed" && r.install_state !== "removed" && r.block_code !== "own_app" && r.retry_recommended !== false && !notStartedForAdmin(r))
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

const STAGES = ["prepare", "preflight", "download", "verify", "backup", "apply", "post_verify", "close", "stop_services", "start_services", "wait_finish", "wait_prompt", "refresh"] as const;

/** 진행 단계의 문구 키. 모르는 단계는 일반 문구를 쓴다. */
export function stageKey(stage: string) {
  const known = STAGES.find((s) => s === stage);
  return known ? (`stage.${known}` as const) : ("update.stage_other" as const);
}

/**
 * 지금 항목의 막대와 받은 크기, 이번 실행 전체의 크기. 크기를 모르면 비율과 남은 크기를 만들지 않는다.
 * winget은 전체 크기를 알려 주기 전까지 `total_bytes`가 없다.
 */
export function downloadState(progress: UpdateProgressEvent | null) {
  const downloading = progress?.stage === "download";
  const total = (downloading && progress.total_bytes) || null;
  const done = progress?.downloaded_bytes ?? 0;
  const runDone = progress?.run_downloaded_bytes ?? 0;
  const runTotal = progress?.run_total_bytes ?? 0;
  return {
    bar: total === null ? null : { value: done, max: total },
    item: downloading && done > 0 ? { done, total, left: total === null ? null : Math.max(0, total - done) } : null,
    run: runTotal > 0 ? { done: runDone, total: runTotal, left: progress?.run_total_incomplete ? null : Math.max(0, runTotal - runDone) } : null,
  };
}

/** 실행 전체의 크기에 들지 않는 도구. 각 도구가 직접 받는다. */
export function uncountedTools(items: readonly Pick<UpdatePlanItem, "method">[]): string {
  return [...new Set(items.filter((i) => isToolItem(i) || isSystemManager(i.method)).map((i) => i.method))].join(", ");
}

/** winget의 다운로드가 거의 진행되지 않을 때의 안내. `tip`은 다른 내려받기 방식을 권하는 경우이다. */
export function slowDownload(progress: UpdateProgressEvent | null) {
  return progress?.download_slow ? { tip: progress.downloader_hint === "wininet" } : null;
}

/** 진행 창의 단추. 취소할 수 없는 설치 단계에서는 이번 항목까지만 하고 멈추는 것만 남는다. */
export function runControls(progress: UpdateProgressEvent | null, cancelling: boolean) {
  const refreshing = progress?.stage === "refresh";
  return {
    cancel: Boolean(progress?.cancellable || cancelling) && !refreshing,
    stopAfter: progress !== null && progress.item_index < progress.item_total && !refreshing && !cancelling,
    // "적용 중"이라는 말은 적용이 시작된 뒤에만 맞다. 준비 단계는 곧 취소할 수 있는 다운로드로 넘어간다.
    notCancellable:
      progress !== null && !progress.cancellable && !cancelling && !refreshing && progress.stage !== "prepare" && progress.stage !== "preflight",
  };
}

/** 창을 닫아서는 끝나지 않는 프로세스에서 먼저 닫을 프로그램과 멈출 서비스의 이름 */
export function restarters(processes: readonly RunningProcess[]) {
  const names = (values: (string | null | undefined)[]) => [...new Set(values.filter((v): v is string => Boolean(v)))].join(", ");
  return {
    parents: names(processes.filter((p) => p.respawned).map((p) => p.parent_name)),
    services: names(processes.filter((p) => p.is_service).map((p) => p.service_display_name || p.service_name)),
  };
}

/** 결과 문장에 서비스 이름이 없을 때만 따로 적을 서비스 */
export function unnamedServices(result: Pick<UpdateItemResult, "blocking_processes" | "reason_i18n">): string {
  return result.reason_i18n?.code === "result_service_process_running" ? "" : restarters(result.blocking_processes ?? []).services;
}

/** 새 버전이 따로 설치되어 남은 기존 항목. 목록에 있어야 삭제 창을 열 수 있다. */
export function previousEntry(result: Pick<UpdateItemResult, "app_id" | "separate_install">, apps: readonly AppEntry[]): AppEntry | null {
  return result.separate_install?.previous_remains ? (apps.find((a) => a.id === result.app_id) ?? null) : null;
}

/**
 * 기존 버전을 먼저 지운다는 말을 카드에 되풀이하지 않는다. 확인란과 "기존 버전 처리" 줄이 이미 말한다.
 * 지울 "수도" 있는 항목은 그 구분이 줄에만 있으므로 줄을 남긴다.
 */
export function removalRows(item: Pick<UpdatePlanItem, "upgrade_behavior" | "update_risk">, boxes: readonly StartBox[]) {
  const code = item.update_risk?.reason_i18n?.code;
  return {
    riskReason: !(removesPrevious(item.upgrade_behavior) && (code === "risk_removes_first" || code === "risk_may_remove_first")),
    behavior: !(item.upgrade_behavior === "uninstall_previous" && boxes.some((b) => b.check === "allow_uninstall_previous")),
  };
}
