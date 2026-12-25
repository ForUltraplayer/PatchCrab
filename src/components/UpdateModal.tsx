/**
 * @file UpdateModal.tsx
 * @brief 선택한 프로그램 업데이트 확인·진행·결과 대화상자(취소 가능/불가 단계 구분)
 */
import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  RefreshCw,
  Shield,
  ShieldAlert,
  XCircle,
} from "lucide-react";
import { openExternalUrl } from "../api.ts";
import {
  formatDisplayVersionForUi,
  getAppRisk,
  outcomeLabel,
  riskReasonText,
  riskTierColors,
  riskTierLabel,
  safeHttpsUrl,
} from "../format.ts";
import { messageText, t } from "../i18n.ts";
import { RiskGlyph } from "./DetailPane.tsx";
import { impactOf } from "../selection.ts";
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
  onClose: () => void;
  onRefreshPlan: (assetOverrides?: Record<string, string>) => Promise<void>;
  onExcludeItems: (appIds: string[], assetOverrides?: Record<string, string>) => Promise<void>;
  onIncludeItem: (appId: string, assetOverrides?: Record<string, string>) => Promise<void>;
  onProtectApp: (appId: string) => Promise<void>;
  onExecute: (options: UpdateExecuteOptions) => Promise<void>;
  onCancelRun: () => Promise<void>;
  onRollback: (appId: string, backupId?: string) => Promise<void>;
}

/** npm · uv 도구는 파일이 아니라 설치 명령을 실행한다. */
function isToolItem(item: UpdatePlanItem): boolean {
  return item.method === "npm" || item.method === "uv";
}

function isItemBlocked(item: UpdatePlanItem): boolean {
  return (
    Boolean(item.blocked_reason) ||
    item.running_processes.length > 0 ||
    item.needs_asset_selection
  );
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
  if (isToolItem(item)) return t("update.tool_verified", { manager: item.method });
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

function stageLabel(stage: string): string {
  switch (stage) {
    case "preflight":
    case "download":
    case "verify":
    case "backup":
    case "apply":
    case "post_verify":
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
  onClose,
  onRefreshPlan,
  onExcludeItems,
  onIncludeItem,
  onProtectApp,
  onExecute,
  onCancelRun,
  onRollback,
}: UpdateModalProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);

  const [allowUnverified, setAllowUnverified] = useState(false);
  const [allowOwnerChange, setAllowOwnerChange] = useState(false);
  const [allowProtected, setAllowProtected] = useState(false);
  const [allowRecent, setAllowRecent] = useState(false);
  const [allowVersionMismatch, setAllowVersionMismatch] = useState(false);
  const [overrides, setOverrides] = useState<Record<string, string>>({});

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open) {
      setAllowUnverified(false);
      setAllowOwnerChange(false);
      setAllowProtected(false);
      setAllowRecent(false);
      setAllowVersionMismatch(false);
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

  // 계획 ID, 대상 목록, 파일 선택이 바뀌면 별도 확인 체크를 모두 해제한다.
  useEffect(() => {
    setAllowUnverified(false);
    setAllowOwnerChange(false);
    setAllowProtected(false);
    setAllowRecent(false);
    setAllowVersionMismatch(false);
  }, [planSignature]);

  const blockedActiveItems = useMemo(() => items.filter(isItemBlocked), [items]);
  const recentItems = useMemo(() => items.filter((i) => i.is_recent), [items]);
  const ownerChangedItems = useMemo(() => items.filter((i) => i.owner_changed), [items]);
  const unverifiedItems = useMemo(
    () =>
      items.filter(
        (i) => !i.blocked_reason && i.selected_asset !== null && i.verification.kind === "none",
      ),
    [items],
  );
  const versionMismatchItems = useMemo(
    () => items.filter((i) => !i.blocked_reason && Boolean(i.asset_version_mismatch)),
    [items],
  );
  const protectedItems = useMemo(() => items.filter((i) => i.protected), [items]);

  const hasHardBlocked = blockedActiveItems.length > 0;
  const hasRecent = recentItems.length > 0;
  const hasOwnerChanged = ownerChangedItems.length > 0;
  const hasUnverified = unverifiedItems.length > 0;
  const hasVersionMismatch = versionMismatchItems.length > 0;
  const hasProtected = protectedItems.length > 0;

  const canStart = useMemo(() => {
    if (!plan || items.length === 0 || busy) return false;
    if (hasHardBlocked) return false;
    if (hasRecent && !allowRecent) return false;
    if (hasOwnerChanged && !allowOwnerChange) return false;
    if (hasUnverified && !allowUnverified) return false;
    if (hasVersionMismatch && !allowVersionMismatch) return false;
    if (hasProtected && !allowProtected) return false;
    return true;
  }, [
    plan,
    items.length,
    busy,
    hasHardBlocked,
    hasRecent,
    allowRecent,
    hasOwnerChanged,
    allowOwnerChange,
    hasUnverified,
    allowUnverified,
    hasVersionMismatch,
    allowVersionMismatch,
    hasProtected,
    allowProtected,
  ]);

  const highImpactCount = (plan?.items ?? []).filter((item) => impactOf(item) === "high").length;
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
        if (stage !== "running") onClose();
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

      <div className="app-scroll min-h-0 flex-1 overflow-y-auto px-5 py-4">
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
            {plan.running_as_admin && (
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
                  {t("update.admin_banner")}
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

            {blockedActiveItems.length > 0 && (
              <div
                role="status"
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
                        {isToolItem(item) ? t("update.tool_command") : t("update.target")}
                      </dt>
                      <dd className="m-0 break-all">
                        {isToolItem(item) ? (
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

                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("update.running")}</dt>
                      <dd className="m-0">
                        {isRunning ? (
                          <span
                            className="font-medium"
                            style={{ color: "var(--a-check)" }}
                          >
                            {t("update.running_yes", {
                              processes: item.running_processes.join(", "),
                            })}
                          </span>
                        ) : (
                          <span style={{ color: "var(--a-ink-muted)" }}>{t("update.running_no")}</span>
                        )}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>{t("common.roll_back")}</dt>
                      <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                        {item.can_rollback
                          ? isToolItem(item)
                            ? t("update.tool_rollback")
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
                          <span>{messageText(item.blocked_reason_i18n, item.blocked_reason)}</span>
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

            {(hasRecent ||
              hasOwnerChanged ||
              hasUnverified ||
              hasVersionMismatch ||
              hasProtected) && (
              <div
                className="flex flex-col gap-2 rounded-md p-3.5"
                style={{
                  backgroundColor: "var(--a-surface-subtle)",
                  border: "1px solid var(--a-border)",
                  fontSize: 13,
                }}
              >
                <div className="font-semibold">{t("update.extra_checks")}</div>
                {hasRecent && (
                  <label className="flex cursor-pointer items-start gap-2">
                    <input
                      type="checkbox"
                      checked={allowRecent}
                      onChange={(e) => setAllowRecent(e.target.checked)}
                      className="mt-0.5"
                    />
                    <span>
                      {t("update.allow_recent", { apps: formatAffectedApps(recentItems) })}
                    </span>
                  </label>
                )}
                {hasOwnerChanged && (
                  <label className="flex cursor-pointer items-start gap-2">
                    <input
                      type="checkbox"
                      checked={allowOwnerChange}
                      onChange={(e) => setAllowOwnerChange(e.target.checked)}
                      className="mt-0.5"
                    />
                    <span>
                      {t("update.allow_owner_change", { apps: formatAffectedApps(ownerChangedItems) })}
                    </span>
                  </label>
                )}
                {hasVersionMismatch && (
                  <label className="flex cursor-pointer items-start gap-2">
                    <input
                      type="checkbox"
                      checked={allowVersionMismatch}
                      onChange={(e) => setAllowVersionMismatch(e.target.checked)}
                      className="mt-0.5"
                    />
                    <span>
                      {t("update.allow_version_mismatch", { apps: formatAffectedApps(versionMismatchItems) })}
                    </span>
                  </label>
                )}
                {hasUnverified && (
                  <label className="flex cursor-pointer items-start gap-2">
                    <input
                      type="checkbox"
                      checked={allowUnverified}
                      onChange={(e) => setAllowUnverified(e.target.checked)}
                      className="mt-0.5"
                    />
                    <span>
                      {t("update.allow_unverified", { apps: formatAffectedApps(unverifiedItems) })}
                    </span>
                  </label>
                )}
                {hasProtected && (
                  <label className="flex cursor-pointer items-start gap-2">
                    <input
                      type="checkbox"
                      checked={allowProtected}
                      onChange={(e) => setAllowProtected(e.target.checked)}
                      className="mt-0.5"
                    />
                    <span>
                      {t("update.allow_protected", { apps: formatAffectedApps(protectedItems) })}
                    </span>
                  </label>
                )}
              </div>
            )}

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
          <div className="flex flex-col gap-4 py-6">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <div className="font-semibold" style={{ fontSize: 15 }}>
                  {progress?.app_name ?? t("update.preparing")}
                </div>
                <div style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
                  {progress ? `${stageLabel(progress.stage)} · ${messageText(progress.message_i18n, progress.message)}` : t("update.starting")}
                </div>
              </div>
              <span
                className="rounded-md px-2.5 py-1 font-medium"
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
            </div>
            <progress
              value={
                progress?.total_bytes && progress.total_bytes > 0
                  ? progress.downloaded_bytes
                  : undefined
              }
              max={progress?.total_bytes ?? 1}
              className="h-2 w-full"
            />
            {progress && progress.downloaded_bytes > 0 && (
              <div
                className="tabular-nums text-right"
                style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
              >
                {formatBytes(progress.downloaded_bytes)}
                {progress.total_bytes ? ` / ${formatBytes(progress.total_bytes)}` : ""}
              </div>
            )}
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
                      border: "1px solid var(--a-border)",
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
                        <span style={{ fontSize: 12, color: meta.color }}>{meta.label}</span>
                      </div>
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
                    {r.next_action && (
                      <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        {t("common.next_action", { action: messageText(r.next_action_i18n, r.next_action) })}
                      </div>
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
                  </li>
                );
              })}
            </ul>
          </div>
        )}
      </div>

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

        <div className="flex items-center gap-2">
          {stage === "confirm" && (
            <>
              <button
                type="button"
                onClick={onClose}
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
                disabled={!canStart}
                onClick={() =>
                  void onExecute({
                    allow_unverified: allowUnverified,
                    allow_owner_change: allowOwnerChange,
                    allow_protected: allowProtected,
                    allow_recent: allowRecent,
                    allow_version_mismatch: allowVersionMismatch,
                  })
                }
                className="h-8 cursor-pointer rounded-md px-3.5 font-medium disabled:opacity-50"
                style={{
                  fontSize: 13,
                  backgroundColor: "var(--a-accent)",
                  color: "var(--a-accent-text)",
                  border: 0,
                }}
              >
                {busy ? t("update.preparing_button") : t("update.start", { count: items.length })}
              </button>
            </>
          )}
          {stage === "running" && (
            <button
              type="button"
              disabled={!progress?.cancellable}
              onClick={() => void onCancelRun()}
              className="h-8 cursor-pointer rounded-md px-3 font-medium disabled:opacity-50"
              style={{
                fontSize: 13,
                backgroundColor: "var(--a-surface)",
                border: "1px solid var(--a-border-strong)",
                color: "var(--a-ink)",
              }}
            >
              {progress?.cancellable ? t("common.cancel") : t("update.cannot_cancel")}
            </button>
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
