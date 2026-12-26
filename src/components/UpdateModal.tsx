/**
 * @file UpdateModal.tsx
 * @brief 선택한 프로그램 업데이트 확인·진행·결과 대화상자(취소 가능/불가 단계 구분)
 */
import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Download,
  ExternalLink,
  Hourglass,
  RefreshCw,
  Shield,
  ShieldAlert,
  XCircle,
} from "lucide-react";
import { openExternalUrl, reopenApp, stopAfterCurrent } from "../api.ts";
import {
  formatDisplayVersionForUi,
  getAppRisk,
  outcomeLabel,
  riskReasonText,
  riskTierColors,
  riskTierLabel,
  safeHttpsUrl,
} from "../format.ts";
import { errorText, messageText, t } from "../i18n.ts";
import { CloseControl, useCloser } from "./CloseRunning.tsx";
import { CopyCommand } from "./CopyCommand.tsx";
import { ProblemActions } from "./ProblemActions.tsx";
import { RiskGlyph } from "./DetailPane.tsx";
import { impactOf, isSystemManager, removesPrevious } from "../selection.ts";
import {
  adminContinuable,
  changesOthers,
  countAdmin,
  countAttention,
  finishedCounts,
  finishedTotal,
  isItemBlocked,
  requiredChecks,
  retryable,
  startBlock,
  type StartCheck,
} from "../updateRun.ts";
import type {
  UpdateExecuteOptions,
  UpdatePlan,
  UpdatePlanItem,
  UpdateProgressEvent,
  UpdateRunSummary,
} from "../types.ts";

export type UpdateModalStage = "confirm" | "running" | "result";

interface UpdateModalProps {
  open: boolean;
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
  onProtectApp: (appId: string) => Promise<void>;
  onExecute: (options: UpdateExecuteOptions) => Promise<void>;
  onCancelRun: () => Promise<void>;
  onRollback: (appId: string, backupId?: string) => Promise<void>;
  /** 멈춘 뒤 남은 항목을 다시 골라 확인 단계를 연다. */
  onResume: (appIds: string[]) => Promise<void>;
  /** 관리자 권한 항목을 먼저 실행하느라 남겨 둔 항목 */
  restIds: string[];
  linux: boolean;
  onContinueAsAdmin: (appIds: string[], assetOverrides: Record<string, string>, restIds: string[]) => Promise<void>;
  reportsOpen: boolean;
  onDiagnose: (appId: string) => void;
}

/** npm · uv 도구는 파일이 아니라 설치 명령을 실행한다. */
function isToolItem(item: UpdatePlanItem): boolean {
  return item.method === "npm" || item.method === "uv";
}

function formatAffectedApps(list: UpdatePlanItem[]): string {
  const names = list
    .slice(0, 3)
    .map((i) => i.app_name)
    .join(", ");
  return list.length <= 3
    ? t("update.affected", { count: list.length, names })
    : t("update.affected_more", { count: list.length, names, rest: list.length - 3 });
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

function verificationLabel(item: UpdatePlanItem): string {
  if (isToolItem(item) || isSystemManager(item.method)) return t("update.tool_verified", { manager: item.method });
  const info = item.verification;
  const source = messageText(info.checksum_asset_name_i18n, info.checksum_asset_name);
  return info.kind === "checksum_file" && source
    ? t("verification.checksum_file_named", { source })
    : t(`verification.${info.kind}`);
}

function assetReason(asset: UpdatePlanItem["asset_candidates"][number]): string {
  return asset.reason_i18n?.length
    ? asset.reason_i18n.map((m) => messageText(m)).join(" · ")
    : asset.reason;
}

function formatBytes(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0) return t("bytes.unknown");
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

/** 0이면 "크기 확인 안 됨"이 아니라 아직 받지 않았거나 다 받은 것이다. */
function receivedText(bytes: number): string {
  return bytes > 0 ? formatBytes(bytes) : "0 MB";
}

function stageLabel(stage: string): string {
  switch (stage) {
    case "preflight":
    case "download":
    case "verify":
    case "backup":
    case "apply":
    case "post_verify":
    case "close":
    case "stop_services":
    case "start_services":
    case "wait_finish":
    case "refresh":
      return t(`stage.${stage}`);
    default:
      return t("update.stage_other");
  }
}

export function UpdateModal({
  open,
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
  onResume,
  restIds,
  onContinueAsAdmin,
  linux,
  reportsOpen,
  onDiagnose,
}: UpdateModalProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);

  const blockedRef = useRef<HTMLDivElement>(null);
  const checksRef = useRef<HTMLFieldSetElement>(null);

  const [checked, setChecked] = useState<StartCheck[]>([]);
  const [overrides, setOverrides] = useState<Record<string, string>>({});
  const [stopping, setStopping] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  /** 업데이트하려고 닫은 프로그램 가운데 다시 열 수 있는 것 */
  const [reopenable, setReopenable] = useState<string[]>([]);
  const [reopenError, setReopenError] = useState<string | null>(null);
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
      setReopenable([]);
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
    setReopenError(null);
  }, [stage]);

  const blockedActiveItems = items.filter(isItemBlocked);
  const changingOthers = plan ? changesOthers(plan, changedIds) : [];
  const alsoChanged = plan?.also_changed ?? [];
  const checks = requiredChecks(items, changingOthers);
  const block = startBlock(items, busy, checked, changingOthers);
  const adminCount = countAdmin(items);
  const attentionCount = countAttention(items);
  const closable = items.filter((i) => i.running_processes.length > 0 && !i.close_block && !closer.views[i.app_id]);
  const removed = (runResult?.results ?? []).filter((r) => r.install_state === "removed");
  const notRun = runResult?.not_run ?? [];
  const adminIds = adminContinuable(linux, plan, stage === "result" ? [...excludedItems, ...(runResult?.results ?? [])] : items);
  const retryIds = runResult ? retryable(runResult).filter((id) => !adminIds.includes(id)) : [];
  const runBytes = { done: progress?.run_downloaded_bytes ?? 0, total: progress?.run_total_bytes ?? 0 };
  const isLastItem = progress !== null && progress.item_index >= progress.item_total;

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

  const showBlock = () => {
    const target =
      block?.kind === "blocked_items"
        ? blockedRef.current
        : checksRef.current?.querySelector<HTMLInputElement>("input:not(:checked)");
    target?.scrollIntoView({ block: "center" });
    target?.focus({ preventScroll: true });
  };

  const continueAsAdmin = () => {
    const rest = stage === "result" ? notRun.map((n) => n.app_id) : items.map((i) => i.app_id);
    void onContinueAsAdmin(adminIds, overrides, rest.filter((id) => !adminIds.includes(id)));
  };

  const adminBanner = adminIds.length > 0 && (
    <div
      data-testid="continue-as-admin"
      className="flex flex-wrap items-center justify-between gap-2.5 rounded-md px-3.5 py-2.5"
      style={{ backgroundColor: "var(--a-banner-bg)", border: "1px solid var(--a-banner-border)", fontSize: 13 }}
    >
      <span className="inline-flex min-w-0 flex-1 basis-64 items-start gap-2">
        <Shield aria-hidden="true" size={15} className="mt-0.5 shrink-0" style={{ color: "var(--a-recent)" }} />
        <span className="min-w-0 break-words">{t("update.admin_continue_hint", { count: adminIds.length })}</span>
      </span>
      <button
        type="button"
        disabled={busy}
        onClick={continueAsAdmin}
        className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
        style={{
          fontSize: 12,
          backgroundColor: "var(--a-surface)",
          border: "1px solid var(--a-border-strong)",
          color: "var(--a-ink)",
        }}
      >
        {t("update.admin_continue", { count: adminIds.length })}
      </button>
    </div>
  );

  const highImpactCount = items.filter((item) => impactOf(item) === "high").length;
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
      <div
        className="shrink-0 px-5 py-4"
        style={{ borderBottom: "1px solid var(--a-border)" }}
      >
        <h1
          ref={titleRef}
          id="update-modal-title"
          tabIndex={-1}
          className="m-0 font-semibold"
          style={{ fontSize: 16, outline: "none" }}
        >
          {titleText}
        </h1>
        {stage === "confirm" && plan && (
          <p className="m-0 mt-1" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
            {t("update.confirm_hint")}
          </p>
        )}
      </div>

      {/* 창 뒤의 본문 오류 띠는 가려지므로 창이 열려 있는 동안의 오류는 여기에 표시한다. */}
      {error && (
        <div
          role="alert"
          data-testid="update-error"
          className="flex shrink-0 items-start justify-between gap-3 px-5 py-2.5"
          style={{
            backgroundColor: "var(--a-error-bg)",
            borderBottom: "1px solid var(--a-error-border)",
            fontSize: 13,
          }}
        >
          <span className="inline-flex min-w-0 items-start gap-2">
            <XCircle
              aria-hidden="true"
              size={15}
              className="mt-0.5 shrink-0"
              style={{ color: "var(--a-check)" }}
            />
            <span className="min-w-0 break-words">{error}</span>
          </span>
          <button
            type="button"
            onClick={onDismissError}
            className="shrink-0 cursor-pointer border-0 bg-transparent underline"
            style={{ fontSize: 13, color: "var(--a-check)" }}
          >
            {t("update.dismiss_error")}
          </button>
        </div>
      )}

      {/* 창의 높이는 내용에 맞춰진다. flex-1은 WebKitGTK에서 내용의 높이를 0으로 계산해 창이 접힌다. */}
      <div className="app-scroll min-h-0 flex-auto overflow-y-auto px-5 py-4">
        {stage === "confirm" && plan && (
          <div className="flex flex-col gap-4">
            {highImpactCount > 0 && (
              <div
                role="status"
                data-testid="high-impact-count"
                className="flex items-start gap-2.5 rounded-md px-3.5 py-2.5 font-medium"
                style={{
                  backgroundColor: "var(--a-risk-when-bg)",
                  border: "1px solid var(--a-risk-when-fg)",
                  color: "var(--a-risk-when-fg)",
                  fontSize: 13,
                }}
              >
                <AlertTriangle aria-hidden="true" size={15} className="mt-0.5 shrink-0" />
                <span>{t("update.high_impact", { count: highImpactCount })}</span>
              </div>
            )}
            {(attentionCount > 0 || adminCount > 0) && (
              <p
                data-testid="admin-count"
                className="m-0 flex items-start gap-2.5 px-3.5"
                style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
              >
                <Shield aria-hidden="true" size={15} className="mt-0.5 shrink-0" />
                <span>
                  {attentionCount > 0
                    ? t("update.attention_first", { count: attentionCount, total: items.length })
                    : t("update.admin_count", { count: adminCount, total: items.length })}
                </span>
              </p>
            )}
            {plan.download && items.length > 0 && (plan.download.known_bytes > 0 || plan.download.unknown_items > 0) && (
              <p
                data-testid="download-estimate"
                className="m-0 flex items-start gap-2.5 px-3.5"
                style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
              >
                <Download aria-hidden="true" size={15} className="mt-0.5 shrink-0" />
                <span>
                  {[
                    plan.download.known_bytes > 0 &&
                      t("update.download_known", { size: formatBytes(plan.download.known_bytes) }),
                    plan.download.unknown_items > 0 &&
                      t("update.download_unknown", { count: plan.download.unknown_items }),
                  ]
                    .filter(Boolean)
                    .join(" ")}
                </span>
              </p>
            )}
            {items.length > 0 && plan.download?.shortages?.map((short) => (
              <div
                key={`${short.app_id}-${short.drive}`}
                role="status"
                data-testid="disk-short"
                className="flex items-start gap-2.5 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-error-bg)",
                  border: "1px solid var(--a-error-border)",
                  fontSize: 13,
                }}
              >
                <AlertTriangle
                  aria-hidden="true"
                  size={15}
                  className="mt-0.5 shrink-0"
                  style={{ color: "var(--a-check)" }}
                />
                <span className="min-w-0 break-words">
                  {t("update.disk_short", {
                    drive: short.drive,
                    name: short.app_name,
                    needed: formatBytes(short.needed_bytes),
                    free: receivedText(short.free_bytes),
                  })}
                </span>
              </div>
            ))}
            {(plan.for_admin || plan.running_as_admin || plan.other_account) && (
              <div
                role="status"
                className="flex items-start gap-2.5 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-banner-bg)",
                  border: "1px solid var(--a-banner-border)",
                  fontSize: 13,
                }}
              >
                <AlertTriangle
                  aria-hidden="true"
                  size={15}
                  className="mt-0.5 shrink-0"
                  style={{ color: "var(--a-recent)" }}
                />
                <span>
                  {t(
                    plan.other_account
                      ? "update.other_account_banner"
                      : plan.for_admin
                        ? "update.admin_plan_banner"
                        : "update.admin_banner",
                  )}
                </span>
              </div>
            )}

            {plan.fullscreen_active && (
              <div
                role="status"
                className="flex items-start gap-2.5 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-banner-bg)",
                  border: "1px solid var(--a-banner-border)",
                  fontSize: 13,
                }}
              >
                <AlertTriangle
                  aria-hidden="true"
                  size={15}
                  className="mt-0.5 shrink-0"
                  style={{ color: "var(--a-recent)" }}
                />
                <span>
                  {t("update.fullscreen_banner")}
                </span>
              </div>
            )}

            {adminBanner}

            {blockedActiveItems.length > 0 && (
              <div
                ref={blockedRef}
                role="status"
                tabIndex={-1}
                className="flex flex-wrap items-center justify-between gap-2.5 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-error-bg)",
                  border: "1px solid var(--a-error-border)",
                  fontSize: 13,
                }}
              >
                <span className="inline-flex min-w-0 flex-1 items-start gap-2">
                  <AlertTriangle
                    aria-hidden="true"
                    size={15}
                    className="mt-0.5 shrink-0"
                    style={{ color: "var(--a-check)" }}
                  />
                  <span>
                    {t("update.blocked_banner", { count: blockedActiveItems.length })}
                  </span>
                </span>
                <button
                  type="button"
                  disabled={busy || items.length === blockedActiveItems.length}
                  onClick={() =>
                    void onExcludeItems(
                      blockedActiveItems.map((i) => i.app_id),
                      overrides,
                    )
                  }
                  className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
                  style={{
                    fontSize: 12,
                    backgroundColor: "var(--a-surface)",
                    border: "1px solid var(--a-border-strong)",
                    color: "var(--a-ink)",
                  }}
                >
                  {t("update.exclude_blocked", { count: blockedActiveItems.length })}
                </button>
              </div>
            )}

            {closable.length > 0 && (
              <div
                data-testid="close-all"
                className="flex flex-wrap items-center justify-between gap-2.5 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-banner-bg)",
                  border: "1px solid var(--a-banner-border)",
                  fontSize: 13,
                }}
              >
                <span className="min-w-0 flex-1 basis-64 break-words">
                  {t("close.running_list", {
                    count: closable.length,
                    names: closable.map((i) => i.app_name).join(", "),
                  })}
                </span>
                {closable.length > 1 && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => closer.request(closable.map((i) => i.app_id))}
                    className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
                    style={{
                      fontSize: 12,
                      backgroundColor: "var(--a-surface)",
                      border: "1px solid var(--a-border-strong)",
                      color: "var(--a-ink)",
                    }}
                  >
                    {t("close.all", { count: closable.length })}
                  </button>
                )}
              </div>
            )}

            {alsoChanged.length > 0 && (
              <div
                data-testid="also-changed"
                className="flex items-start gap-2 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-banner-bg)",
                  border: "1px solid var(--a-banner-border)",
                  fontSize: 13,
                }}
              >
                <AlertTriangle
                  aria-hidden="true"
                  size={15}
                  className="mt-0.5 shrink-0"
                  style={{ color: "var(--a-recent)" }}
                />
                <div className="min-w-0 flex-1">
                  <div>{t("update.also_changed", { count: alsoChanged.length })}</div>
                  <ul className="app-scroll m-0 mt-1 max-h-32 list-none overflow-y-auto p-0" style={{ fontSize: 12 }}>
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
                  </ul>
                </div>
              </div>
            )}

            {items.length === 0 && (
              <div
                className="rounded-md px-3.5 py-6 text-center"
                style={{
                  backgroundColor: "var(--a-surface-subtle)",
                  border: "1px solid var(--a-border)",
                  fontSize: 13,
                  color: "var(--a-ink-muted)",
                }}
              >
                {t("update.none_included")}
              </div>
            )}

            <ul className="m-0 flex list-none flex-col gap-3 p-0">
              {items.map((item) => {
                const isRunning = item.running_processes.length > 0;
                const releaseHref = safeHttpsUrl(item.release_url);
                return (
                  <li
                    key={item.app_id}
                    className="flex flex-col gap-2.5 rounded-md p-3.5"
                    style={{
                      backgroundColor: "var(--a-bg)",
                      border: "1px solid var(--a-border)",
                    }}
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="font-semibold" style={{ fontSize: 14 }}>
                        {item.app_name}
                      </div>
                      <div className="flex flex-wrap items-center gap-2.5">
                        <div className="tabular-nums" style={{ fontSize: 13 }}>
                          <span style={{ color: "var(--a-ink-muted)" }}>
                            {formatDisplayVersionForUi(item.from_version)}
                          </span>
                          <span style={{ color: "var(--a-ink-subtle)" }}> → </span>
                          <strong style={{ color: "var(--a-accent)" }}>
                            {formatDisplayVersionForUi(item.to_version)}
                          </strong>
                        </div>
                        <button
                          type="button"
                          disabled={busy}
                          aria-label={t("update.exclude_label", { name: item.app_name })}
                          onClick={() => void onExcludeItems([item.app_id], overrides)}
                          className="h-7 shrink-0 cursor-pointer rounded px-2 disabled:opacity-50"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border)",
                            color: "var(--a-ink-muted)",
                          }}
                        >
                          {t("update.exclude")}
                        </button>
                      </div>
                    </div>

                    <dl
                      className="m-0 grid grid-cols-[108px_minmax(0,1fr)] gap-x-3 gap-y-1.5"
                      style={{ fontSize: 13 }}
                    >
                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.method")}</dt>
                      <dd className="m-0">{t(`method.${item.method}`)}</dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.risk")}</dt>
                      <dd className="m-0 flex flex-wrap items-center gap-2">
                        {(() => {
                          const riskInfo = getAppRisk(item);
                          const colors = riskTierColors(riskInfo.tier);
                          return (
                            <>
                              <span
                                className="inline-flex items-center gap-1 rounded px-2 py-0.5 font-medium whitespace-nowrap"
                                style={{
                                  fontSize: 12,
                                  backgroundColor: colors.bg,
                                  color: colors.fg,
                                }}
                              >
                                <RiskGlyph tier={riskInfo.tier} size={12} />
                                <span>{riskTierLabel(riskInfo.tier, riskInfo.unclassified)}</span>
                              </span>
                              {riskInfo.source === "user" && (
                                <span
                                  className="rounded px-1.5 py-0.5 whitespace-nowrap"
                                  style={{
                                    fontSize: 11,
                                    backgroundColor: "var(--a-surface-subtle)",
                                    color: "var(--a-ink-muted)",
                                    border: "1px solid var(--a-border)",
                                  }}
                                >
                                  {t("common.set_by_user")}
                                </span>
                              )}
                              <span style={{ color: "var(--a-ink-muted)" }}>
                                {riskReasonText(riskInfo)}
                              </span>
                            </>
                          );
                        })()}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>
                        {item.command ? t("update.tool_command") : t("update.target")}
                      </dt>
                      <dd className="m-0 break-all">
                        {item.command ? (
                          <code style={{ fontFamily: "Consolas, monospace", fontSize: 12 }}>{item.command}</code>
                        ) : item.method === "winget"
                          ? item.winget_source
                            ? t("update.winget_target", {
                                id: item.winget_id ?? t("unknown"),
                                source: item.winget_source,
                              })
                            : item.winget_id ?? t("unknown")
                          : item.selected_asset
                            ? `${item.selected_asset.name} (${formatBytes(item.selected_asset.size)})`
                            : t("update.no_file")}
                      </dd>

                      {isToolItem(item) && (
                        <>
                          <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.tool_location")}</dt>
                          <dd className="m-0 break-all" style={{ color: "var(--a-ink-muted)" }}>
                            {item.install_location ?? t("unknown")}
                          </dd>
                        </>
                      )}

                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.verification")}</dt>
                      <dd
                        className="m-0"
                        style={{
                          color:
                            item.verification.kind === "none"
                              ? "var(--a-check)"
                              : "var(--a-ink)",
                        }}
                      >
                        {verificationLabel(item)}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.admin")}</dt>
                      <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                        {item.requires_admin ? t("update.admin_maybe") : t("update.admin_no")}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.install_scope")}</dt>
                      <dd data-testid="item-scope" className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                        {t(`install_scope.${item.install_scope ?? "unknown"}`)}
                        {item.both_scopes && !item.blocked_reason && item.install_scope !== "unknown" && (
                          <div className="font-medium" style={{ color: "var(--a-check)" }}>
                            {t("update.both_scopes", { scope: t(`install_scope.${item.install_scope!}`) })}
                          </div>
                        )}
                      </dd>

                      {item.upgrade_behavior && (
                        <>
                          <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.behavior")}</dt>
                          <dd
                            className="m-0"
                            data-upgrade-behavior={item.upgrade_behavior}
                            style={{
                              color: item.upgrade_behavior === "install" ? "var(--a-ink-muted)" : "var(--a-check)",
                              fontWeight: item.upgrade_behavior === "install" ? 400 : 500,
                            }}
                          >
                            {t(`upgrade_behavior.${item.upgrade_behavior}`)}
                          </dd>
                        </>
                      )}

                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.running")}</dt>
                      <dd className="m-0">
                        {isRunning ? (
                          <div className="flex flex-col items-stretch gap-1.5">
                            <span className="font-medium break-words" style={{ color: "var(--a-check)" }}>
                              {t("update.running_yes", {
                                processes: item.running_processes.join(", "),
                              })}
                            </span>
                            <CloseControl
                              target={item}
                              closer={closer}
                              label={t("close.with_update")}
                              disabled={busy}
                            />
                          </div>
                        ) : item.running_unknown ? (
                          <span style={{ color: "var(--a-check)" }}>{t("update.running_unknown")}</span>
                        ) : (
                          <span style={{ color: "var(--a-ink-muted)" }}>{t("update.running_no")}</span>
                        )}
                      </dd>

                      {(item.services?.length ?? 0) > 0 && (
                        <>
                          <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.services")}</dt>
                          <dd data-testid="item-services" className="m-0 break-words" style={{ color: "var(--a-ink-muted)" }}>
                            {t("update.services_stop", { services: item.services!.map((s) => s.display_name).join(", ") })}
                          </dd>
                        </>
                      )}

                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("common.roll_back")}</dt>
                      <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                        {item.can_rollback
                          ? isToolItem(item)
                            ? t("update.tool_rollback")
                            : isSystemManager(item.method)
                            ? t("update.system_rollback")
                            : t("update.rollback_yes")
                          : t("update.rollback_no")}
                      </dd>
                    </dl>

                    {isToolItem(item) && (
                      <p
                        className="m-0 flex items-start gap-1.5"
                        style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={13}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-recent)" }}
                        />
                        <span>{t("update.tool_scripts")}</span>
                      </p>
                    )}

                    {item.asset_candidates.length > 1 && (
                      <div className="pt-1">
                        <label
                          htmlFor={`asset-select-${item.app_id}`}
                          className="mb-1 block font-medium"
                          style={{
                            fontSize: 12,
                            color: item.needs_asset_selection
                              ? "var(--a-check)"
                              : "var(--a-ink-muted)",
                          }}
                        >
                          {item.needs_asset_selection
                            ? t("update.pick_file")
                            : t("update.other_file")}
                        </label>
                        <select
                          id={`asset-select-${item.app_id}`}
                          value={overrides[item.app_id] ?? item.selected_asset?.name ?? ""}
                          onChange={(e) => {
                            const next = { ...overrides, [item.app_id]: e.target.value };
                            setOverrides(next);
                            void onRefreshPlan(next);
                          }}
                          className="h-8 w-full rounded-md px-2.5"
                          style={{
                            fontSize: 13,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border-strong)",
                            color: "var(--a-ink)",
                          }}
                        >
                          {item.asset_candidates.map((c) => (
                            <option key={c.name} value={c.name}>
                              {c.name} ({formatBytes(c.size)} · {assetReason(c)})
                            </option>
                          ))}
                        </select>
                      </div>
                    )}

                    {item.blocked_reason && (
                      <div
                        className="flex flex-wrap items-center justify-between gap-2 rounded px-2.5 py-2"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-error-bg)",
                          border: "1px solid var(--a-error-border)",
                        }}
                      >
                        <span className="inline-flex min-w-0 flex-1 items-start gap-1.5">
                          <XCircle
                            aria-hidden="true"
                            size={14}
                            className="mt-0.5 shrink-0"
                            style={{ color: "var(--a-check)" }}
                          />
                          <span>
                            {messageText(item.blocked_reason_i18n, item.blocked_reason)}
                            {(item.block_code === "winget_upgrade_denied" ||
                              item.block_code === "winget_package_not_found") &&
                              ` ${messageText({ code: "next_use_own_updater" })}`}
                          </span>
                        </span>
                        {releaseHref && (
                          <button
                            type="button"
                            onClick={() => void openExternalUrl(releaseHref)}
                            className="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded px-2 font-medium"
                            style={{
                              fontSize: 12,
                              backgroundColor: "var(--a-surface)",
                              border: "1px solid var(--a-border-strong)",
                              color: "var(--a-ink)",
                            }}
                          >
                            <ExternalLink aria-hidden="true" size={12} />
                            <span>{t("common.open_release_page")}</span>
                          </button>
                        )}
                      </div>
                    )}

                    {!item.blocked_reason && removesPrevious(item.upgrade_behavior) && (
                      <div
                        data-testid="removes-previous"
                        className="flex items-start gap-2 rounded px-2.5 py-2"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-error-bg)",
                          border: "1px solid var(--a-error-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-check)" }}
                        />
                        <span>
                          {item.upgrade_behavior === "uninstall_previous"
                            ? t("update.removes_previous")
                            : t("update.may_remove_previous")}
                        </span>
                      </div>
                    )}

                    {!item.blocked_reason && item.driver && (
                      <div
                        data-testid="driver-warning"
                        className="flex items-start gap-2 rounded px-2.5 py-2"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-error-bg)",
                          border: "1px solid var(--a-error-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-check)" }}
                        />
                        <span>{t("update.driver_warning")}</span>
                      </div>
                    )}

                    {!item.blocked_reason && item.modified_portable && (
                      <div
                        data-testid="modified-portable"
                        className="flex items-start gap-2 rounded px-2.5 py-2"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-error-bg)",
                          border: "1px solid var(--a-error-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-check)" }}
                        />
                        <span>
                          {[
                            t("update.modified_portable", { file: item.modified_portable.file }),
                            item.modified_portable.version &&
                              t("update.modified_portable_version", { version: item.modified_portable.version }),
                          ]
                            .filter(Boolean)
                            .join(" ")}
                        </span>
                      </div>
                    )}

                    {!item.blocked_reason && item.locale_change && (
                      <div
                        data-testid="locale-change"
                        className="flex items-start gap-2 rounded px-2.5 py-2"
                        style={{
                          fontSize: 13,
                          backgroundColor: "var(--a-error-bg)",
                          border: "1px solid var(--a-error-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-check)" }}
                        />
                        <span>{t("update.locale_change", { installed: item.locale_change.installed, new: item.locale_change.new })}</span>
                      </div>
                    )}

                    {!item.blocked_reason && item.asset_version_warning && (
                      <div
                        className="flex items-start gap-2 rounded px-2.5 py-1.5"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-banner-bg)",
                          border: "1px solid var(--a-banner-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-recent)" }}
                        />
                        <span>{messageText(item.asset_version_warning_i18n, item.asset_version_warning)}</span>
                      </div>
                    )}

                    {item.installer_format_warning && (
                      <div
                        className="flex items-start gap-2 rounded px-2.5 py-1.5"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-banner-bg)",
                          border: "1px solid var(--a-banner-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-recent)" }}
                        />
                        <span>{messageText(item.installer_format_warning_i18n, item.installer_format_warning)}</span>
                      </div>
                    )}

                    {!item.blocked_reason && item.scope_warning && (
                      <div
                        data-testid="scope-warning"
                        className="flex items-start gap-2 rounded px-2.5 py-1.5"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-banner-bg)",
                          border: "1px solid var(--a-banner-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-recent)" }}
                        />
                        <span>{messageText(item.scope_warning_i18n, item.scope_warning)}</span>
                      </div>
                    )}

                    {item.owner_changed && (
                      <div
                        className="flex items-start gap-2 rounded px-2.5 py-1.5"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-banner-bg)",
                          border: "1px solid var(--a-banner-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-recent)" }}
                        />
                        <span>
                          {t("update.owner_changed", {
                            detail: messageText(
                              item.owner_change_detail_i18n,
                              item.owner_change_detail,
                            ),
                          })}
                        </span>
                      </div>
                    )}

                    {item.is_recent && (
                      <div
                        className="flex items-start gap-2 rounded px-2.5 py-1.5"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-banner-bg)",
                          border: "1px solid var(--a-banner-border)",
                        }}
                      >
                        <AlertTriangle
                          aria-hidden="true"
                          size={14}
                          className="mt-0.5 shrink-0"
                          style={{ color: "var(--a-recent)" }}
                        />
                        <span>
                          {t("update.recent", { count: item.release_age_days ?? 0 })}
                        </span>
                      </div>
                    )}

                    {item.modified_warning && (
                      <div
                        className="flex flex-wrap items-center justify-between gap-2 rounded px-2.5 py-2"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-error-bg)",
                          border: "1px solid var(--a-error-border)",
                        }}
                      >
                        <span className="inline-flex min-w-0 flex-1 items-start gap-1.5">
                          <ShieldAlert
                            aria-hidden="true"
                            size={14}
                            className="mt-0.5 shrink-0"
                            style={{ color: "var(--a-check)" }}
                          />
                          <span>{messageText(item.modified_warning_i18n, item.modified_warning)}</span>
                        </span>
                        <button
                          type="button"
                          onClick={() => void onProtectApp(item.app_id)}
                          className="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded px-2 font-medium"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border-strong)",
                            color: "var(--a-ink)",
                          }}
                        >
                          <Shield aria-hidden="true" size={12} />
                          <span>{t("common.set_dont_overwrite")}</span>
                        </button>
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>

            {excludedItems.length > 0 && (
              <div
                className="flex flex-col gap-2 rounded-md p-3.5"
                style={{
                  backgroundColor: "var(--a-surface-subtle)",
                  border: "1px solid var(--a-border)",
                  fontSize: 13,
                }}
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
                        style={{
                          backgroundColor: "var(--a-bg)",
                          border: "1px solid var(--a-border)",
                        }}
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
                        <button
                          type="button"
                          disabled={busy}
                          aria-label={t("update.include_label", { name: ex.app_name })}
                          onClick={() => void onIncludeItem(ex.app_id, overrides)}
                          className="h-7 shrink-0 cursor-pointer rounded px-2.5 font-medium disabled:opacity-50"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border-strong)",
                            color: "var(--a-ink)",
                          }}
                        >
                          {t("update.include")}
                        </button>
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
                    {t("update.position", { current: progress.item_index, total: progress.item_total })}
                  </span>
                  <span
                    data-testid="finished-counts"
                    style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
                  >
                    {finishedCounts(progress.completed)
                      .map(([outcome, count]) =>
                        t("update.finished_count", { outcome: t(`outcome.${outcome}`), count }),
                      )
                      .join(" · ")}
                  </span>
                </div>
                <progress
                  aria-labelledby="update-position"
                  value={finishedTotal(progress.completed)}
                  max={progress.item_total}
                  className="ak-progress h-2 w-full"
                />
                {runBytes.total > 0 && (
                  <div
                    data-testid="run-bytes"
                    className="tabular-nums break-words"
                    style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                  >
                    {t("update.run_bytes", {
                      done: receivedText(runBytes.done),
                      total: formatBytes(runBytes.total),
                      left: receivedText(runBytes.total - runBytes.done),
                    })}
                  </div>
                )}
              </div>
            )}
            <div role="status">
              {(cancelling || stopping) && progress?.stage !== "refresh" && (
                <div
                  data-testid={cancelling ? "update-cancelling" : "update-stopping"}
                  className="rounded-md px-3 py-2 font-medium"
                  style={{
                    backgroundColor: "var(--a-banner-bg)",
                    border: "1px solid var(--a-banner-border)",
                    fontSize: 13,
                  }}
                >
                  {t(cancelling ? "update.cancel_pending" : "update.stop_pending")}
                </div>
              )}
            </div>
            <div
              className="flex flex-col gap-3 rounded-md p-3.5"
              style={{ backgroundColor: "var(--a-bg)", border: "1px solid var(--a-border)" }}
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div role="status" className="min-w-0 flex-1">
                  <div className="font-semibold break-words" style={{ fontSize: 15 }}>
                    {progress?.app_name ?? t("update.preparing")}
                  </div>
                  <div className="break-words" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
                    {progress ? `${stageLabel(progress.stage)} · ${messageText(progress.message_i18n, progress.message)}` : t("update.starting")}
                  </div>
                </div>
                {!cancelling && (
                  <span
                    className="shrink-0 rounded-md px-2.5 py-1 font-medium"
                    style={{
                      fontSize: 12,
                      backgroundColor: progress?.cancellable
                        ? "var(--a-accent-soft)"
                        : "var(--a-surface-subtle)",
                      color: progress?.cancellable
                        ? "var(--a-accent)"
                        : "var(--a-ink-muted)",
                    }}
                  >
                    {progress?.cancellable ? t("update.cancellable") : t("update.not_cancellable")}
                  </span>
                )}
              </div>
              <div role="status">
                {progress?.waiting_for && (
                  <div
                    data-testid="update-waiting"
                    className="flex items-start gap-2.5 rounded-md px-3 py-2"
                    style={{
                      backgroundColor: "var(--a-banner-bg)",
                      border: "1px solid var(--a-banner-border)",
                      fontSize: 13,
                    }}
                  >
                    <Hourglass
                      aria-hidden="true"
                      size={15}
                      className="mt-0.5 shrink-0"
                      style={{ color: "var(--a-recent)" }}
                    />
                    <span>{t(`update.waiting.${progress.waiting_for}`)}</span>
                  </div>
                )}
              </div>
              <progress
                aria-label={progress ? stageLabel(progress.stage) : t("update.preparing")}
                value={
                  progress?.stage === "download" && progress.total_bytes
                    ? progress.downloaded_bytes
                    : undefined
                }
                max={progress?.total_bytes || 1}
                className="ak-progress h-2 w-full"
              />
              {progress?.stage === "download" && progress.downloaded_bytes > 0 && (
                <div
                  className="tabular-nums text-right"
                  style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                >
                  {progress.total_bytes
                    ? t("update.item_bytes", {
                        done: formatBytes(progress.downloaded_bytes),
                        total: formatBytes(progress.total_bytes),
                        left: receivedText(progress.total_bytes - progress.downloaded_bytes),
                      })
                    : formatBytes(progress.downloaded_bytes)}
                </div>
              )}
            </div>
          </div>
        )}

        {stage === "result" && runResult && (
          <div className="flex flex-col gap-4">
            <div
              className="tabular-nums rounded-md px-3.5 py-2.5"
              style={{
                backgroundColor: "var(--a-surface-subtle)",
                border: "1px solid var(--a-border)",
                fontSize: 13,
              }}
            >
              {t("update.result_summary", {
                succeeded: runResult.succeeded,
                reboot: runResult.reboot_required,
                cancelled: runResult.user_cancelled,
                unverified: runResult.needs_verification,
                failed: runResult.failed,
              })}
            </div>

            {removed.length > 0 && (
              <div
                role="alert"
                data-testid="removed-banner"
                className="flex items-start gap-2.5 rounded-md px-3.5 py-3"
                style={{
                  backgroundColor: "var(--a-error-bg)",
                  border: "2px solid var(--a-check)",
                  fontSize: 14,
                }}
              >
                <XCircle aria-hidden="true" size={18} className="mt-0.5 shrink-0" style={{ color: "var(--a-check)" }} />
                <div className="min-w-0 break-words">
                  <strong>
                    {t("update.removed_title", {
                      count: removed.length,
                      names: removed.map((r) => r.app_name).join(", "),
                    })}
                  </strong>
                  <div className="mt-0.5" style={{ fontSize: 13 }}>
                    {t("update.removed_hint")}
                  </div>
                </div>
              </div>
            )}

            {(runResult.refresh_error || reopenError) && (
              <div
                role="alert"
                className="rounded-md px-3.5 py-2.5 break-words"
                style={{
                  backgroundColor: "var(--a-banner-bg)",
                  border: "1px solid var(--a-banner-border)",
                  fontSize: 13,
                }}
              >
                {runResult.refresh_error && (
                  <div>{messageText(runResult.refresh_error_i18n, runResult.refresh_error)}</div>
                )}
                {reopenError && <div>{reopenError}</div>}
              </div>
            )}

            {notRun.length > 0 && (
              <div
                data-testid="not-run"
                className="flex flex-wrap items-start justify-between gap-2.5 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-surface-subtle)",
                  border: "1px solid var(--a-border)",
                  fontSize: 13,
                }}
              >
                <div className="min-w-0 flex-1 basis-64">
                  <div className="font-semibold">{t("update.not_run_title", { count: notRun.length })}</div>
                  <div className="mt-0.5 break-words" style={{ color: "var(--a-ink-muted)" }}>
                    {notRun.map((n) => n.app_name).join(", ")}
                  </div>
                  {notRun[0].reason === "network_lost" && (
                    <div className="mt-1 break-words">{t("update.not_run_network")}</div>
                  )}
                </div>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void onResume(notRun.map((n) => n.app_id))}
                  className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
                  style={{
                    fontSize: 13,
                    backgroundColor: "var(--a-surface)",
                    border: "1px solid var(--a-border-strong)",
                    color: "var(--a-ink)",
                  }}
                >
                  {t("update.resume", { count: notRun.length })}
                </button>
              </div>
            )}

            {adminBanner}

            {restIds.length > 0 && (
              <div
                data-testid="rest-items"
                className="flex flex-wrap items-center justify-between gap-2.5 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-surface-subtle)",
                  border: "1px solid var(--a-border)",
                  fontSize: 13,
                }}
              >
                <span className="min-w-0 flex-1 basis-64">{t("update.rest_title", { count: restIds.length })}</span>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void onResume(restIds)}
                  className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
                  style={{
                    fontSize: 13,
                    backgroundColor: "var(--a-surface)",
                    border: "1px solid var(--a-border-strong)",
                    color: "var(--a-ink)",
                  }}
                >
                  {t("update.resume", { count: restIds.length })}
                </button>
              </div>
            )}

            {retryIds.length > 0 && (
              <div
                data-testid="retry-failed"
                className="flex flex-wrap items-center justify-between gap-2.5 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-surface-subtle)",
                  border: "1px solid var(--a-border)",
                  fontSize: 13,
                }}
              >
                <span className="min-w-0 flex-1 basis-64">{t("update.failed_title", { count: retryIds.length })}</span>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void onResume(retryIds)}
                  className="h-8 shrink-0 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
                  style={{
                    fontSize: 13,
                    backgroundColor: "var(--a-surface)",
                    border: "1px solid var(--a-border-strong)",
                    color: "var(--a-ink)",
                  }}
                >
                  {t("update.retry_failed", { count: retryIds.length })}
                </button>
              </div>
            )}

            {(runResult.history_warnings?.length ?? 0) > 0 && (
              <div
                role="alert"
                className="flex flex-col gap-1 rounded-md px-3.5 py-2.5"
                style={{
                  backgroundColor: "var(--a-banner-bg)",
                  border: "1px solid var(--a-banner-border)",
                  fontSize: 13,
                }}
              >
                {runResult.history_warnings?.map((w, i) => (
                  <div key={w} className="inline-flex items-start gap-2">
                    <AlertTriangle
                      aria-hidden="true"
                      size={14}
                      className="mt-0.5 shrink-0"
                      style={{ color: "var(--a-recent)" }}
                    />
                    <span>{messageText(runResult.history_warnings_i18n?.[i], w)}</span>
                  </div>
                ))}
              </div>
            )}

            <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
              {runResult.results.map((r) => {
                const meta = outcomeLabel(r.outcome);
                return (
                  <li
                    key={`${r.app_id}-${r.outcome}`}
                    className="flex flex-col gap-1.5 rounded-md p-3.5"
                    style={{
                      backgroundColor: "var(--a-bg)",
                      border: `1px solid ${r.install_state === "removed" ? "var(--a-check)" : "var(--a-border)"}`,
                    }}
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="inline-flex items-center gap-2 font-semibold" style={{ fontSize: 14 }}>
                        {r.outcome === "succeeded" ? (
                          <CheckCircle2 aria-hidden="true" size={16} style={{ color: meta.color }} />
                        ) : r.outcome === "failed" ? (
                          <XCircle aria-hidden="true" size={16} style={{ color: meta.color }} />
                        ) : (
                          <AlertTriangle aria-hidden="true" size={16} style={{ color: meta.color }} />
                        )}
                        <span>{r.app_name}</span>
                        <span style={{ fontSize: 12, color: meta.color }}>
                          {r.install_state === "removed" ? t("install_state.removed") : meta.label}
                        </span>
                      </div>
                      {reopenable.includes(r.app_id) && r.install_state !== "removed" && (
                        <button
                          type="button"
                          onClick={() => {
                            setReopenable((prev) => prev.filter((id) => id !== r.app_id));
                            reopenApp(r.app_id).catch((err) => setReopenError(errorText(err)));
                          }}
                          className="h-7 cursor-pointer rounded-md px-2.5"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border-strong)",
                            color: "var(--a-ink)",
                          }}
                        >
                          {t("close.reopen")}
                        </button>
                      )}
                      {r.can_rollback && r.backup_id && (
                        <button
                          type="button"
                          disabled={busy}
                          onClick={() => void onRollback(r.app_id, r.backup_id!)}
                          className="h-7 cursor-pointer rounded-md px-2.5 disabled:opacity-50"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border-strong)",
                            color: "var(--a-ink)",
                          }}
                        >
                          {t("common.roll_back")}
                        </button>
                      )}
                    </div>
                    <div style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>{messageText(r.reason_i18n, r.reason)}</div>
                    {r.install_state && r.install_state !== "removed" && (
                      <div data-install-state={r.install_state} style={{ fontSize: 13 }}>
                        {t("update.install_state", { state: t(`install_state.${r.install_state}`) })}
                      </div>
                    )}
                    {r.scope_change && (
                      <div data-testid="scope-change" className="font-medium" style={{ fontSize: 13, color: "var(--a-check)" }}>
                        {messageText(r.scope_change.message_i18n, r.scope_change.message)}
                      </div>
                    )}
                    {r.services
                      ?.filter((s) => s.warning)
                      .map((s) => (
                        <div key={s.name} data-testid="service-warning" className="font-medium break-words" style={{ fontSize: 13, color: "var(--a-check)" }}>
                          {messageText(s.warning_i18n, s.warning)}
                        </div>
                      ))}
                    {r.next_action && (
                      <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        {t("common.next_action", { action: messageText(r.next_action_i18n, r.next_action) })}
                      </div>
                    )}
                    {r.reinstall_command && (
                      <div style={{ fontSize: 13 }}>
                        <CopyCommand command={r.reinstall_command} />
                      </div>
                    )}
                    {(r.outcome === "failed" || r.outcome === "needs_verification") && (
                      <ProblemActions
                        appId={r.app_id}
                        code={r.reason_i18n?.code ?? r.block_code ?? undefined}
                        reportsOpen={reportsOpen}
                        onDiagnose={onDiagnose}
                      />
                    )}
                    {r.verified_version && (
                      <div className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        {t("update.verified_version", {
                          version: formatDisplayVersionForUi(r.verified_version),
                        })}
                      </div>
                    )}
                    {(r.preserved_config_files?.length ?? 0) > 0 && (
                      <div
                        className="flex flex-col gap-1 rounded px-2.5 py-2"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-surface-subtle)",
                          border: "1px solid var(--a-border)",
                        }}
                      >
                        <div className="font-medium">{t("update.config_kept")}</div>
                        {r.preserved_config_files?.map((cfg) => (
                          <div key={cfg.relative_path} className="break-all" style={{ color: "var(--a-ink-muted)" }}>
                            {cfg.relative_path} ·{" "}
                            {t("update.config_new_default", { path: cfg.new_default_path })}
                          </div>
                        ))}
                      </div>
                    )}
                    {(r.leftover_files?.length ?? 0) > 0 && (
                      <div
                        data-testid="leftover-files"
                        className="flex flex-col gap-1 rounded px-2.5 py-2"
                        style={{
                          fontSize: 12,
                          backgroundColor: "var(--a-surface-subtle)",
                          border: "1px solid var(--a-border)",
                        }}
                      >
                        <div className="font-medium">{t("update.leftover_files", { count: r.leftover_files?.length ?? 0 })}</div>
                        <ul
                          tabIndex={0}
                          aria-label={t("update.leftover_files", { count: r.leftover_files?.length ?? 0 })}
                          className="app-scroll m-0 max-h-32 list-none overflow-y-auto p-0"
                          style={{ color: "var(--a-ink-muted)" }}
                        >
                          {r.leftover_files?.map((file) => (
                            <li key={file} className="break-all">
                              {file}
                            </li>
                          ))}
                        </ul>
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>
          </div>
        )}
      </div>

      {/* 목록이 길어도 실행 조건이 가려지지 않도록 스크롤 영역 밖에 둔다. */}
      {stage === "confirm" && checks.length > 0 && (
        <fieldset
          ref={checksRef}
          data-testid="start-checks"
          className="app-scroll m-0 flex min-w-0 shrink-0 flex-col gap-2 overflow-y-auto border-0 px-5 py-3"
          style={{
            maxHeight: "min(30vh, 220px)",
            borderTop: "1px solid var(--a-border-strong)",
            fontSize: 13,
          }}
        >
          <legend className="float-left w-full p-0 font-semibold">{t("update.extra_checks")}</legend>
          {checks.map(({ check, items: affected }) => (
            <label key={check} className="flex cursor-pointer items-start gap-2">
              <input
                type="checkbox"
                checked={checked.includes(check)}
                onChange={(e) =>
                  setChecked((prev) =>
                    e.target.checked ? [...prev, check] : prev.filter((c) => c !== check),
                  )
                }
                className="mt-0.5 shrink-0"
              />
              <span className="min-w-0 break-words">
                {t(`update.check.${check}`, { apps: formatAffectedApps(affected) })}
              </span>
            </label>
          ))}
        </fieldset>
      )}

      <div
        className="flex shrink-0 flex-wrap items-center justify-between gap-2 px-5 py-3"
        style={{
          backgroundColor: "var(--a-surface-subtle)",
          borderTop: "1px solid var(--a-border)",
        }}
      >
        <div>
          {stage === "confirm" && (
            <button
              type="button"
              disabled={busy}
              onClick={() => void onRefreshPlan(overrides)}
              className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-2.5 disabled:opacity-50"
              style={{
                fontSize: 13,
                backgroundColor: "var(--a-surface)",
                border: "1px solid var(--a-border)",
                color: "var(--a-ink)",
              }}
            >
              <RefreshCw aria-hidden="true" size={13} />
              <span>{t("update.recheck")}</span>
            </button>
          )}
        </div>

        {stage === "confirm" && (
          <div role="status" id="update-start-reason" className="min-w-0 flex-1 basis-56 text-right" style={{ fontSize: 13 }}>
            {block &&
              (block.kind === "blocked_items" || block.kind === "unchecked" ? (
                <button
                  type="button"
                  onClick={showBlock}
                  className="cursor-pointer border-0 bg-transparent p-0 text-right font-medium underline underline-offset-2"
                  style={{ fontSize: 13, color: "var(--a-check)" }}
                >
                  {t(`update.start_block.${block.kind}`, { count: block.count })}
                </button>
              ) : (
                <span style={{ color: "var(--a-ink-muted)" }}>
                  {t(`update.start_block.${block.kind}`)}
                </span>
              ))}
          </div>
        )}

        <div className="ml-auto flex items-center gap-2">
          {stage === "confirm" && (
            <>
              <button
                type="button"
                onClick={close}
                className="h-8 cursor-pointer rounded-md px-3"
                style={{
                  fontSize: 13,
                  backgroundColor: "var(--a-surface)",
                  border: "1px solid var(--a-border)",
                  color: "var(--a-ink)",
                }}
              >
                {t("common.close")}
              </button>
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
                  void onExecute({
                    allow_unverified: checked.includes("allow_unverified"),
                    allow_owner_change: checked.includes("allow_owner_change"),
                    allow_protected: checked.includes("allow_protected"),
                    allow_recent: checked.includes("allow_recent"),
                    allow_version_mismatch: checked.includes("allow_version_mismatch"),
                    allow_scope_change: checked.includes("allow_scope_change"),
                    allow_uninstall_previous: checked.includes("allow_uninstall_previous"),
                    allow_stop_services: checked.includes("allow_stop_services"),
                    allow_driver_update: checked.includes("allow_driver_update"),
                    allow_overwrite_modified: checked.includes("allow_overwrite_modified"),
                    allow_locale_change: checked.includes("allow_locale_change"),
                    allow_system_changes: checked.includes("allow_system_changes"),
                  });
                }}
                className="ak-run-btn h-8 cursor-pointer rounded-md px-3.5 font-medium"
                style={{ fontSize: 13 }}
              >
                {busy
                  ? t("update.preparing_button")
                  : t(plan?.for_admin ? "update.start_as_admin" : "update.start", { count: items.length })}
              </button>
            </>
          )}
          {stage === "running" && (
            <div className="flex flex-wrap justify-end gap-2">
              {progress?.cancellable && (
                <button
                  type="button"
                  disabled={cancelling}
                  onClick={() => {
                    setCancelling(true);
                    void onCancelRun();
                  }}
                  className="ak-cancel-btn min-h-8 cursor-pointer rounded-md px-3 font-medium"
                  style={{ fontSize: 13 }}
                >
                  {t("update.cancel_download")}
                </button>
              )}
              {/* 마지막 항목이나 목록 갱신 단계에서는 멈출 것이 없고, 취소는 되돌릴 수 없다. */}
              <button
                type="button"
                disabled={isLastItem || progress === null || progress.stage === "refresh" || cancelling}
                onClick={() => void changeStop(!stopping)}
                className="ak-cancel-btn min-h-8 cursor-pointer rounded-md px-3 font-medium"
                style={{ fontSize: 13 }}
              >
                {stopping ? t("update.stop_undo") : t("update.stop_after")}
              </button>
            </div>
          )}
          {stage === "result" && (
            <button
              type="button"
              onClick={onClose}
              className="h-8 cursor-pointer rounded-md px-3.5 font-medium"
              style={{
                fontSize: 13,
                backgroundColor: "var(--a-accent)",
                color: "var(--a-accent-text)",
                border: 0,
              }}
            >
              {t("common.close")}
            </button>
          )}
        </div>
      </div>
    </dialog>
  );
}
