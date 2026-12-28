/**
 * @file UpdateModal.tsx
 * @brief 선택한 프로그램 업데이트 확인·진행·결과 대화상자(취소 가능/불가 단계 구분)
 */
import { useEffect, useId, useRef, useState } from "react";
import { Download, FolderSync, Hourglass, RefreshCw, Shield } from "lucide-react";
import { estimateBackupSizes, stopAfterCurrent } from "../api.ts";
import { messageText, t } from "../i18n.ts";
import { impactOf, rollbackCapable } from "../selection.ts";
import {
  PLAN_CARD,
  adminContinuable,
  blockGroups,
  changesOthers,
  countAdmin,
  countAttention,
  downloadState,
  executeOptions,
  finishedCounts,
  finishedTotal,
  firstOpenCard,
  isItemBlocked,
  nextCard,
  outOfView,
  retryable,
  runControls,
  slowDownload,
  splitForReview,
  stageKey,
  startBlock,
  startBoxes,
  topCards,
  uncountedTools,
  type Rollbacks,
  type StartBox,
} from "../updateRun.ts";
import type {
  AppEntry,
  UpdateExecuteOptions,
  UpdatePlan,
  UpdatePlanItem,
  UpdateProgressEvent,
  UpdateRunSummary,
} from "../types.ts";
import { useCloser } from "./CloseRunning.tsx";
import { ActionButton, Banner, CloseButton, DialogError, MoreList, NameLinks } from "./DialogParts.tsx";
import { CheckRows, UpdateItemCard, cardId, formatBytes } from "./UpdateItemCard.tsx";
import { UpdateResult } from "./UpdateResult.tsx";

export type UpdateModalStage = "confirm" | "running" | "result";

interface UpdateModalProps {
  open: boolean;
  keepBackups: boolean;
  /** 배포판 패키지를 되돌릴 수 있는지 알려면 목록의 정보가 필요하다. */
  apps: AppEntry[];
  stage: UpdateModalStage;
  plan: UpdatePlan | null;
  excludedItems: UpdatePlanItem[];
  progress: UpdateProgressEvent | null;
  runResult: UpdateRunSummary | null;
  busy: boolean;
  error: string | null;
  onDismissError: () => void;
  onClose: () => void;
  onRefreshPlan: (assetOverrides?: Record<string, string>) => Promise<void>;
  onExcludeItems: (appIds: string[], assetOverrides?: Record<string, string>) => Promise<void>;
  onIncludeItem: (appId: string, assetOverrides?: Record<string, string>) => Promise<void>;
  onProtectApp: (appId: string, assetOverrides: Record<string, string>) => Promise<void>;
  onExecute: (options: UpdateExecuteOptions) => Promise<void>;
  onCancelRun: () => Promise<void>;
  onRollback: (appId: string, backupId?: string) => Promise<void>;
  rollbacks: Rollbacks;
  /** 멈춘 뒤 남은 항목을 다시 골라 확인 단계를 연다. */
  onResume: (appIds: string[]) => Promise<void>;
  /** 관리자 권한 항목을 먼저 실행하느라 남겨 둔 항목 */
  restIds: string[];
  linux: boolean;
  onContinueAsAdmin: (appIds: string[], assetOverrides: Record<string, string>, restIds: string[]) => Promise<void>;
  reportsOpen: boolean;
  onDiagnose: (appId: string) => void;
  /** 새 버전이 따로 설치되어 남은 기존 항목의 삭제 창을 연다. */
  onUninstall: (app: AppEntry) => void;
}

function shortExcludeReason(item: UpdatePlanItem): string | null {
  if (item.running_processes.length > 0) {
    return t("update.excluded_running", { processes: item.running_processes.join(", ") });
  }
  if (item.blocked_reason) {
    return messageText(item.blocked_reason_i18n, item.blocked_reason);
  }
  if (item.needs_asset_selection) {
    return t("update.excluded_pick_file");
  }
  return null;
}

/** 0이면 "크기 확인 안 됨"이 아니라 아직 받지 않았거나 다 받은 것이다. */
function receivedText(bytes: number): string {
  return bytes > 0 ? formatBytes(bytes) : "0 MB";
}

export function UpdateModal({
  open,
  keepBackups,
  apps,
  stage,
  plan,
  excludedItems,
  progress,
  runResult,
  busy,
  error,
  onDismissError,
  onClose,
  onRefreshPlan,
  onExcludeItems,
  onIncludeItem,
  onProtectApp,
  onExecute,
  onCancelRun,
  onRollback,
  rollbacks,
  onResume,
  restIds,
  onContinueAsAdmin,
  linux,
  reportsOpen,
  onDiagnose,
  onUninstall,
}: UpdateModalProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);

  const bodyRef = useRef<HTMLDivElement>(null);
  const alsoChangedId = useId();

  /** 선택한 확인란의 `StartBox.id` */
  const [checked, setChecked] = useState<string[]>([]);
  const [overrides, setOverrides] = useState<Record<string, string>>({});
  const [stopping, setStopping] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  /** 업데이트하려고 닫은 프로그램 가운데 다시 열 수 있는 것 */
  const [reopenable, setReopenable] = useState<string[]>([]);
  /** 접힌 줄 가운데 펼친 것 */
  const [opened, setOpened] = useState<string[]>([]);
  /** 다른 패키지도 바꿔야 해서 멈춘 항목. 결과를 본 뒤 다시 할 때 확인받는다. */
  const [changedIds, setChangedIds] = useState<string[]>([]);
  const closer = useCloser(true, (closed) => {
    setReopenable((prev) => [...prev, ...closed.filter((c) => c.reopen).map((c) => c.app_id)]);
    void onRefreshPlan(overrides);
  });

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open) {
      setChecked([]);
      setChangedIds([]);
      setReopenable([]);
      setOpened([]);
      setOverrides({});
      closer.reset();
      if (!dialog.open) {
        dialog.showModal();
        titleRef.current?.focus();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open]);

  const items = plan?.items ?? [];
  // 폴더가 크면 오래 걸리므로 창을 연 뒤에 따로 읽는다.
  const portableIds = items.filter((i) => i.method === "github_portable" && !i.blocked_reason).map((i) => i.app_id).join("\n");
  const [backupSizes, setBackupSizes] = useState<Record<string, number>>({});
  useEffect(() => {
    // 창을 다시 열거나 항목이 막히면 앞에서 잰 크기를 버린다.
    setBackupSizes({});
    if (!open || stage !== "confirm" || !keepBackups || !portableIds) return;
    let current = true;
    estimateBackupSizes(portableIds.split("\n")).then((sizes) => current && setBackupSizes(sizes), () => {});
    return () => {
      current = false;
    };
  }, [open, stage, portableIds, keepBackups]);
  const backupBytes = portableIds.split("\n").reduce((sum, id) => sum + (backupSizes[id] ?? 0), 0);

  const planSignature = `${plan?.plan_id ?? ""}|${items.map((i) => i.fingerprint).join(",")}`;

  useEffect(() => {
    if (runResult) setChangedIds(runResult.results.filter((r) => r.block_code === "system_changes").map((r) => r.app_id));
  }, [runResult]);

  // 계획 ID, 대상 목록, 파일 선택이 바뀌면 별도 확인 체크를 모두 해제한다.
  useEffect(() => {
    setChecked([]);
  }, [planSignature]);

  // 단계가 바뀌면 누르던 단추가 없어지므로 초점을 제목으로 옮긴다.
  useEffect(() => {
    titleRef.current?.focus();
    setStopping(false);
    setCancelling(false);
  }, [stage]);

  const changingOthers = plan ? changesOthers(plan, changedIds) : [];
  const alsoChanged = plan?.also_changed ?? [];
  const boxes = startBoxes(items, changingOthers);
  const planBoxes = boxes.filter((b) => b.card === PLAN_CARD);
  /** 함께 바뀌는 패키지의 확인에 해당하는 프로그램 */
  const changingApps = items.filter((i) => i.method === "apt" && changingOthers.includes(i.app_id));
  const top = topCards(items, changingOthers);
  const block = startBlock(items, busy, checked, changingOthers);
  // 지금 실행할 수 없는 항목은 먼저 실행하는 수에도, 실행 단추의 수에도 넣지 않는다.
  const runnable = items.filter((i) => !isItemBlocked(i));
  // 계획 전체를 관리자 권한으로 실행하므로 항목마다 관리자 확인을 묻지 않는다.
  const elevated = Boolean(plan?.for_admin || plan?.running_as_admin);
  const adminCount = countAdmin(runnable);
  const attentionCount = countAttention(runnable);
  const notRun = runResult?.not_run ?? [];
  const adminIds = adminContinuable(linux, plan, stage === "result" ? [...excludedItems, ...(runResult?.results ?? [])] : items);
  const groups = blockGroups(items, adminIds);
  const closable = groups.close.filter((i) => !closer.views[i.app_id]);
  const shortages = plan?.download?.shortages ?? [];
  const { act, review, rest, folds } = splitForReview(
    items,
    shortages.map((s) => s.app_id),
    changingOthers,
  );
  const retryIds = runResult ? retryable(runResult).filter((id) => !adminIds.includes(id)) : [];
  const download = downloadState(progress);
  const slow = slowDownload(progress);
  const controls = runControls(progress, cancelling);
  const uncounted = uncountedTools(items);

  const changeStop = async (stop: boolean) => {
    setStopping(stop);
    await stopAfterCurrent(stop);
  };

  const close = () => {
    // 창을 닫으면 상태를 볼 수 없으므로 기다리기를 멈춘다. 이미 보낸 요청은 그대로 둔다.
    Object.entries(closer.views)
      .filter(([, view]) => view.step === "closing")
      .forEach(([id]) => closer.stop(id, false));
    onClose();
  };

  /** 확인할 것을 맨 위에 모은다. 그 묶음이 있거나 접는 목록이면 뒤의 묶음에도 제목을 단다. */
  const hasTop = top.length > 0;
  const headed = folds || hasTop;

  /** 초점은 확인란이 아니라 카드에 두어, 읽지 않고 이어서 선택하지 않게 한다. 다 보이는 카드는 스크롤하지 않는다. */
  const moveTo = (cardOf: string) => {
    const target = document.getElementById(cardId(cardOf));
    if (!target || !bodyRef.current) return;
    target.focus({ preventScroll: true });
    if (!outOfView(target.getBoundingClientRect(), bodyRef.current.getBoundingClientRect())) return;
    target.scrollIntoView({ block: "start", behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  };

  /** 카드의 마지막 확인란을 선택하면 다음 카드로 옮긴다. */
  const tick = (box: StartBox, value: boolean) => {
    const next = value ? [...checked, box.id] : checked.filter((id) => id !== box.id);
    setChecked(next);
    const following = nextCard(box, items, changingOthers, next);
    if (following !== null) moveTo(following);
  };

  /** 프로그램의 카드로 이동한다. 파일을 골라야 하면 고르는 칸에 초점을 둔다. */
  const showItem = (appId: string) => {
    const card = document.getElementById(cardId(appId));
    const picking = items.some((i) => i.app_id === appId && !i.blocked_reason && i.needs_asset_selection);
    const target = (picking && card?.querySelector("select")) || card;
    target?.scrollIntoView({ block: "center" });
    target?.focus({ preventScroll: true });
  };

  const blockedKinds = (["admin", "other", "pick", "close"] as const).filter((kind) => groups[kind].length > 0);

  /** 막히지 않아 지금 업데이트할 수 있는 항목의 수 */

  const showBlock = () => {
    if (block?.kind !== "blocked_items") {
      const open = firstOpenCard(items, changingOthers, checked);
      if (open !== null) moveTo(open);
      return;
    }
    const banner = bodyRef.current?.querySelector<HTMLElement>("[data-block-banner]");
    if (blockedKinds[0] === "pick" || !banner) {
      showItem(act.find(isItemBlocked)!.app_id);
      return;
    }
    banner.scrollIntoView({ block: "center" });
    banner.focus({ preventScroll: true });
  };

  const continueAsAdmin = () => {
    const others = stage === "result" ? notRun.map((n) => n.app_id) : items.map((i) => i.app_id);
    void onContinueAsAdmin(adminIds, overrides, others.filter((id) => !adminIds.includes(id)));
  };

  const excludeButton = (blocked: UpdatePlanItem[], label: "update.exclude_blocked" | "update.exclude_running" | "update.exclude_admin") => (
    <ActionButton
      disabled={busy || items.length === blocked.length}
      onClick={() =>
        void onExcludeItems(
          blocked.map((i) => i.app_id),
          overrides,
        )
      }
    >
      {t(label, { count: blocked.length })}
    </ActionButton>
  );

  const adminBanner = adminIds.length > 0 && (
    <Banner
      data-testid="continue-as-admin"
      data-block-banner
      tabIndex={-1}
      icon={<Shield aria-hidden="true" size={15} />}
      actions={
        <>
          <ActionButton disabled={busy} onClick={continueAsAdmin}>
            {t("update.admin_continue", { count: adminIds.length })}
          </ActionButton>
          {stage === "confirm" && excludeButton(groups.admin, "update.exclude_admin")}
        </>
      }
    >
      {t("update.admin_continue_hint", { count: adminIds.length })}{" "}
      {stage === "confirm" && runnable.length > 0 && `${t("update.admin_rest", { count: runnable.length })} `}
      {stage === "confirm" && <NameLinks apps={groups.admin} onShow={showItem} />}
    </Banner>
  );

  const highImpactCount = items.filter((item) => impactOf(item) === "high").length;
  const badgeOf = (item: UpdatePlanItem) =>
    groups.admin.includes(item)
      ? t("outcome.admin_required")
      : item.blocked_reason || groups.other.includes(item)
        ? t("update.badge_blocked")
        : item.needs_asset_selection
          ? t("update.excluded_pick_file")
          : null;

  const card = (item: UpdatePlanItem, foldable: boolean) => (
    <UpdateItemCard
      key={item.app_id}
      item={item}
      rollbackOff={!keepBackups && rollbackCapable(item.method, apps.find((a) => a.id === item.app_id)?.system_package)}
      backupBytes={backupSizes[item.app_id]}
      badge={badgeOf(item)}
      elevated={elevated}
      fold={
        foldable
          ? {
              open: opened.includes(item.app_id),
              toggle: () =>
                setOpened((prev) => (prev.includes(item.app_id) ? prev.filter((id) => id !== item.app_id) : [...prev, item.app_id])),
            }
          : undefined
      }
      busy={busy}
      closer={closer}
      boxes={boxes.filter((b) => b.card === item.app_id)}
      checked={checked}
      onCheck={tick}
      onPickAsset={(name) => {
        const next = { ...overrides, [item.app_id]: name };
        setOverrides(next);
        void onRefreshPlan(next);
      }}
      onExclude={() => void onExcludeItems([item.app_id], overrides)}
      onProtect={() => void onProtectApp(item.app_id, overrides)}
    />
  );

  const packageList = alsoChanged.length > 0 && (
    <>
      <span id={alsoChangedId}>{t("update.also_changed", { count: alsoChanged.length })}</span>
      {changingApps.length > 0 && (
        <div>
          {t("update.also_changed_apps")} <NameLinks apps={changingApps} onShow={showItem} />
        </div>
      )}
      <MoreList first={8} style={{ fontSize: 12 }}>
        {[...alsoChanged]
          .sort((a, b) => Number(a.to !== null) - Number(b.to !== null))
          .map((change) => (
            <li key={change.name} className="break-all">
              {change.to ? (
                `${change.name} ${change.from ?? t("update.new_package")} → ${change.to}`
              ) : (
                <strong style={{ color: "var(--a-check)" }}>
                  {t("update.package_removed", { name: change.name, version: change.from ?? "" })}
                </strong>
              )}
            </li>
          ))}
      </MoreList>
    </>
  );

  const planCard = (
    <li key="plan-card">
      <div
        id={cardId(PLAN_CARD)}
        tabIndex={-1}
        role="group"
        aria-labelledby={alsoChangedId}
        data-testid="also-changed"
        className="ak-item ak-focus-shown"
        style={{ fontSize: 13 }}
      >
        <div>{packageList}</div>
        <CheckRows boxes={planBoxes} checked={checked} onCheck={tick} busy={busy} describedBy={alsoChangedId} />
      </div>
    </li>
  );

  const refreshing = progress?.stage === "refresh";
  const titleText =
    stage === "confirm"
      ? t("update.title_confirm")
      : stage === "running"
        ? t("update.title_running")
        : t("update.title_result");

  return (
    <dialog
      ref={ref}
      aria-labelledby="update-modal-title"
      onCancel={(e) => {
        if (stage === "running") e.preventDefault();
      }}
      onClose={() => {
        if (stage !== "running") close();
      }}
      className="m-auto w-[min(860px,95vw)] max-h-[88vh] flex-col rounded-lg p-0"
      style={{
        display: open ? "flex" : undefined,
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
      }}
    >
      <div className="shrink-0 px-5 py-4" style={{ borderBottom: "1px solid var(--a-border)" }}>
        <h1 ref={titleRef} id="update-modal-title" tabIndex={-1} className="m-0 font-semibold" style={{ fontSize: 16, outline: "none" }}>
          {titleText}
        </h1>
      </div>


      {/* 창의 높이는 내용에 맞춰진다. flex-1은 WebKitGTK에서 내용의 높이를 0으로 계산해 창이 접힌다. */}
      <div ref={bodyRef} data-testid="update-body" className="app-scroll min-h-0 flex-auto overflow-y-auto px-5 py-4">
        {stage === "confirm" && plan && (
          <div className="flex flex-col gap-4">
            {items.length > 1 && highImpactCount > 0 && (
              <Banner role="status" data-testid="high-impact-count" className="font-medium">
                {t("update.high_impact", { count: highImpactCount })}
              </Banner>
            )}
            {items.length > 1 && (attentionCount > 0 || (!elevated && adminCount > 0)) && (
              <p data-testid="admin-count" className="ak-note">
                <Shield aria-hidden="true" size={15} className="mt-0.5 shrink-0" />
                <span>
                  {attentionCount === 0
                    ? t("update.admin_count", { count: adminCount, total: runnable.length })
                    : attentionCount === runnable.length
                      ? t(elevated ? "update.attention_all_elevated" : "update.attention_all", { count: attentionCount })
                      : t(elevated ? "update.attention_first_elevated" : "update.attention_first", { count: attentionCount, total: runnable.length })}
                </span>
              </p>
            )}
            {plan.download && items.length > 0 && (plan.download.known_bytes > 0 || plan.download.unknown_items > 0) && (
              <p data-testid="download-estimate" className="ak-note">
                <Download aria-hidden="true" size={15} className="mt-0.5 shrink-0" />
                <span>
                  {plan.download.known_bytes > 0 && (
                    <span className="block">{t("update.download_known", { size: formatBytes(plan.download.known_bytes) })}</span>
                  )}
                  {plan.download.unknown_items > 0 && (
                    <span className="block">{t("update.download_unknown", { count: plan.download.unknown_items })}</span>
                  )}
                </span>
              </p>
            )}
            {backupBytes > 0 && (
              <p data-testid="backup-estimate" className="ak-note">
                <FolderSync aria-hidden="true" size={15} className="mt-0.5 shrink-0" />
                <span>{t("update.backup_estimate", { size: formatBytes(backupBytes) })}</span>
              </p>
            )}
            {items.length > 0 &&
              shortages.map((short) => (
                <Banner
                  key={`${short.app_id}-${short.drive}`}
                  tone="error"
                  role="status"
                  data-testid="disk-short"
                  actions={
                    <>
                      <ActionButton onClick={() => showItem(short.app_id)}>{t("update.show_card")}</ActionButton>
                      <ActionButton
                        disabled={busy}
                        aria-label={t("update.exclude_label", { name: short.app_name })}
                        onClick={() => void onExcludeItems([short.app_id], overrides)}
                      >
                        {t("update.exclude")}
                      </ActionButton>
                    </>
                  }
                >
                  {t("update.disk_short", {
                    drive: short.drive,
                    name: short.app_name,
                    needed: formatBytes(short.needed_bytes),
                    free: receivedText(short.free_bytes),
                  })}
                </Banner>
              ))}
            {(plan.for_admin || plan.running_as_admin || plan.other_account) && (
              <Banner role="status">
                {t(
                  plan.other_account
                    ? "update.other_account_banner"
                    : plan.for_admin
                      ? "update.admin_plan_banner"
                      : "update.admin_banner",
                  { count: items.length },
                )}
              </Banner>
            )}

            {plan.fullscreen_active && <Banner role="status">{t("update.fullscreen_banner")}</Banner>}

            {adminBanner}

            {groups.other.length > 0 && (
              <Banner tone="error" role="status" data-testid="blocked-banner" data-block-banner tabIndex={-1} actions={excludeButton(groups.other, "update.exclude_blocked")}>
                {t("update.blocked_banner", { count: groups.other.length })}{" "}
                <NameLinks apps={groups.other} onShow={showItem} />
              </Banner>
            )}

            {groups.pick.length > 0 && (
              <Banner role="status" data-testid="pick-banner">
                {t("update.pick_banner", { count: groups.pick.length })} <NameLinks apps={groups.pick} onShow={showItem} />
              </Banner>
            )}

            {closable.length > 0 && (
              <Banner
                data-testid="close-all"
                data-block-banner
                tabIndex={-1}
                actions={
                  <>
                    {closable.length > 1 && (
                      <ActionButton disabled={busy} onClick={() => closer.request(closable.map((i) => i.app_id))}>
                        {t("close.all", { count: closable.length })}
                      </ActionButton>
                    )}
                    {excludeButton(closable, "update.exclude_running")}
                  </>
                }
              >
                {t("close.running_list", { count: closable.length })} <NameLinks apps={closable} onShow={showItem} />
              </Banner>
            )}

            {packageList && planBoxes.length === 0 && <Banner data-testid="also-changed">{packageList}</Banner>}

            {items.length === 0 && (
              <div
                className="rounded-md px-3.5 py-6 text-center"
                style={{ backgroundColor: "var(--a-surface-subtle)", border: "1px solid var(--a-border)", fontSize: 13, color: "var(--a-ink-muted)" }}
              >
                {t("update.none_included")}
              </div>
            )}

            {hasTop && (
              <section data-testid="check-group" aria-labelledby="check-title" className="flex flex-col gap-3">
                <h2 id="check-title" className="ak-group-title">
                  {t("update.extra_checks")}
                </h2>
                <ul className="m-0 flex list-none flex-col gap-3 p-0">
                  {top.map((id) => (id === PLAN_CARD ? planCard : card(act.find((i) => i.app_id === id)!, false)))}
                </ul>
              </section>
            )}
            {review.length > 0 && (
              <section data-testid="review-group" aria-labelledby={headed ? "review-title" : undefined} className="flex flex-col gap-3">
                {headed && (
                  <h2 id="review-title" className="ak-group-title">
                    {t("update.review_group", { count: review.length })}
                  </h2>
                )}
                <ul className="m-0 flex list-none flex-col gap-3 p-0">{review.map((item) => card(item, false))}</ul>
              </section>
            )}
            {rest.length > 0 && (
              <section data-testid="ready-group" aria-labelledby={headed ? "ready-title" : undefined} className="flex flex-col gap-2">
                {headed && (
                  <h2 id="ready-title" className="ak-group-title">
                    {t("update.ready_group", { count: rest.length })}
                  </h2>
                )}
                <ul className={folds ? "ak-ready-list" : "m-0 flex list-none flex-col gap-3 p-0"}>{rest.map((item) => card(item, folds))}</ul>
              </section>
            )}

            {excludedItems.length > 0 && (
              <div
                className="flex flex-col gap-2 rounded-md p-3.5"
                style={{ backgroundColor: "var(--a-surface-subtle)", border: "1px solid var(--a-border)", fontSize: 13 }}
              >
                <div className="font-semibold" style={{ color: "var(--a-ink-muted)" }}>
                  {t("update.excluded_title", { count: excludedItems.length })}
                </div>
                <ul className="m-0 flex list-none flex-col gap-2 p-0">
                  {excludedItems.map((ex) => {
                    const reason = shortExcludeReason(ex);
                    return (
                      <li
                        key={ex.app_id}
                        className="flex flex-wrap items-center justify-between gap-2 rounded px-2.5 py-2"
                        style={{ backgroundColor: "var(--a-bg)", border: "1px solid var(--a-border)" }}
                      >
                        <div className="min-w-0 flex-1">
                          <div className="font-medium" style={{ color: "var(--a-ink-muted)" }}>
                            {ex.app_name}
                          </div>
                          {reason && (
                            <div className="break-words" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                              {reason}
                            </div>
                          )}
                        </div>
                        <ActionButton
                          small
                          disabled={busy}
                          aria-label={t("update.include_label", { name: ex.app_name })}
                          onClick={() => void onIncludeItem(ex.app_id, overrides)}
                        >
                          {t("update.include")}
                        </ActionButton>
                      </li>
                    );
                  })}
                </ul>
              </div>
            )}
          </div>
        )}

        {stage === "running" && (
          <div className="flex flex-col gap-4 py-4">
            {progress && (
              <div className="flex flex-col gap-1.5">
                <div className="tabular-nums flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
                  <span id="update-position" className="font-semibold" style={{ fontSize: 14 }}>
                    {refreshing
                      ? t("update.position_done", { count: finishedTotal(progress.completed), total: progress.item_total })
                      : t("update.position", { current: progress.item_index, total: progress.item_total })}
                  </span>
                  <span data-testid="finished-counts" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
                    {finishedCounts(progress.completed)
                      .map(([outcome, count]) => t("update.finished_count", { outcome: t(`outcome.${outcome}`), count }))
                      .join(" · ")}
                  </span>
                </div>
                <progress
                  aria-labelledby="update-position"
                  value={finishedTotal(progress.completed)}
                  max={progress.item_total}
                  className="ak-progress h-2 w-full"
                />
              </div>
            )}
            <div role="status">
              {(cancelling || stopping) && !refreshing && (
                <Banner icon={null} data-testid={cancelling ? "update-cancelling" : "update-stopping"} className="font-medium">
                  {t(cancelling ? "update.cancel_pending" : "update.stop_pending")}
                </Banner>
              )}
            </div>
            <div className="flex flex-col gap-3 rounded-md p-3.5" style={{ backgroundColor: "var(--a-bg)", border: "1px solid var(--a-border)" }}>
              <div role="status" className="flex flex-col gap-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div data-testid="current-item" className="min-w-0 flex-1">
                    <div className="font-semibold break-words" style={{ fontSize: 15 }}>
                      {refreshing ? t("update.finishing") : progress?.app_name ?? t("update.preparing")}
                    </div>
                    <div className="break-words" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
                      {!progress
                        ? t("update.starting")
                        : refreshing
                          ? messageText(progress.message_i18n, progress.message)
                          : slow
                            ? // 지연 문장은 아래 배너에 적으므로 여기서는 단계만 적는다.
                              t(stageKey(progress.stage))
                            : `${t(stageKey(progress.stage))}\u00a0· ${messageText(progress.message_i18n, progress.message)}`}
                    </div>
                  </div>
                  {controls.notCancellable && (
                    <span
                      className="shrink-0 rounded-md px-2.5 py-1 font-medium"
                      style={{ fontSize: 12, backgroundColor: "var(--a-surface-subtle)", color: "var(--a-ink-muted)" }}
                    >
                      {t("update.not_cancellable")}
                    </span>
                  )}
              </div>
              {progress?.waiting_for && (
                <Banner data-testid="update-waiting" icon={<Hourglass aria-hidden="true" size={15} />}>
                  {t(`update.waiting.${progress.waiting_for}`)}
                </Banner>
              )}
              {slow && progress && (
                <Banner data-testid="slow-download">
                  {messageText(progress.message_i18n, progress.message)}
                  {slow.tip && ` ${t("update.slow_hint")}`}
                </Banner>
              )}
              </div>
              <progress
                aria-label={progress ? t(stageKey(progress.stage)) : t("update.preparing")}
                value={download.bar?.value}
                max={download.bar?.max}
                className="ak-progress h-2 w-full"
              />
              {download.item && (
                <div data-testid="item-bytes" className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
                  {download.item.total === null
                    ? t("update.item_bytes_unknown", { done: formatBytes(download.item.done) })
                    : t("update.item_bytes", {
                        done: formatBytes(download.item.done),
                        total: formatBytes(download.item.total),
                        left: receivedText(download.item.left ?? 0),
                      })}
                </div>
              )}
              {(progress?.resumed_from ?? 0) > 0 && (
                <div data-testid="resumed" className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
                  {t("progress.resumed", { size: formatBytes(progress?.resumed_from) })}
                </div>
              )}
            </div>
            {/* 위의 막대는 개수와 이번 항목이고 이 줄은 실행 전체의 크기라서 비율이 다르다. 카드 밖에 둔다. */}
            {download.run && !refreshing && (
              <p data-testid="run-bytes" className="ak-note tabular-nums">
                <Download aria-hidden="true" size={15} className="mt-0.5 shrink-0" />
                <span>
                  <span className="block">
                    {download.run.left === null
                      ? t("update.run_bytes_at_least", { done: receivedText(download.run.done), total: formatBytes(download.run.total) })
                      : t("update.run_bytes", {
                          done: receivedText(download.run.done),
                          total: formatBytes(download.run.total),
                          left: receivedText(download.run.left),
                        })}
                  </span>
                  {uncounted && <span className="block">{t("update.run_excluded", { tools: uncounted })}</span>}
                </span>
              </p>
            )}
          </div>
        )}

        {stage === "result" && runResult && (
          <UpdateResult
            run={runResult}
            busy={busy}
            restIds={restIds}
            retryIds={retryIds}
            reopenable={reopenable}
            onReopened={(appId) => setReopenable((prev) => prev.filter((id) => id !== appId))}
            adminBanner={adminBanner}
            onRollback={onRollback}
            rollbacks={rollbacks}
            onResume={(ids) => {
              setOverrides({});
              return onResume(ids);
            }}
            reportsOpen={reportsOpen}
            onDiagnose={onDiagnose}
            apps={apps}
            onUninstall={onUninstall}
          />
        )}
      </div>

      <DialogError error={error} onDismiss={onDismissError} testId="update-error" />

      <div className="ak-dialog-foot">
        {stage === "confirm" && (
          <>
            <ActionButton disabled={busy} onClick={() => void onRefreshPlan(overrides)}>
              <RefreshCw aria-hidden="true" size={13} />
              <span>{t("update.recheck")}</span>
            </ActionButton>
            <div role="status" id="update-start-reason" className="ak-foot-status">
              {block &&
                (block.kind === "blocked_items" || block.kind === "unchecked" ? (
                  <button type="button" onClick={showBlock} className="ak-foot-reason">
                    {block.kind === "unchecked"
                      ? t("update.start_block.unchecked", { count: block.count })
                      : t(`update.start_block.${blockedKinds.length === 1 ? blockedKinds[0] : "blocked_items"}`, { count: block.count })}
                  </button>
                ) : (
                  <span style={{ color: "var(--a-ink-muted)" }}>{t(`update.start_block.${block.kind}`)}</span>
                ))}
            </div>
            <div className="ak-foot-actions">
              <CloseButton onClick={close} />
              <button
                type="button"
                // 꺼져 있어도 초점을 받아 이유를 읽을 수 있게 한다.
                aria-disabled={block !== null}
                aria-describedby={block ? "update-start-reason" : undefined}
                onClick={() => {
                  if (block) {
                    showBlock();
                    return;
                  }
                  void onExecute(executeOptions(items, checked, changingOthers));
                }}
                className="ak-run-btn min-h-8 cursor-pointer rounded-md px-3.5 font-medium"
                style={{ fontSize: 13 }}
              >
                {busy
                  ? t("update.preparing_button")
                  : t(plan?.for_admin ? "update.start_as_admin" : "update.start", { count: items.length })}
              </button>
            </div>
          </>
        )}
        {stage === "running" && (
          <>
            <div className="ak-foot-actions">
              {controls.cancel && (
                <ActionButton
                  disabled={cancelling}
                  onClick={() => {
                    setCancelling(true);
                    void onCancelRun();
                  }}
                >
                  {cancelling ? t("update.cancelling") : t("update.cancel_download")}
                </ActionButton>
              )}
              {/* 마지막 항목이나 목록 갱신 단계에서는 멈출 것이 없고, 취소는 되돌릴 수 없어 취소한 뒤에도 고를 수 없다. */}
              {controls.stopAfter && (
                <ActionButton data-testid="stop-after" onClick={() => void changeStop(!stopping)}>
                  {stopping ? t("update.stop_undo") : t("update.stop_after")}
                </ActionButton>
              )}
            </div>
          </>
        )}
        {stage === "result" && (
          <div className="ak-foot-actions">
            <CloseButton onClick={onClose} />
          </div>
        )}
      </div>
    </dialog>
  );
}
