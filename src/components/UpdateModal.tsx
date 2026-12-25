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
  RISK_TIER_LABEL,
  formatDisplayVersionForUi,
  getAppRisk,
  riskTierColors,
  safeHttpsUrl,
} from "../format.ts";
import { RiskGlyph } from "./DetailPane.tsx";
import type {
  HistoryOutcome,
  UpdateExecuteOptions,
  UpdateMethod,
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

function isItemBlocked(item: UpdatePlanItem): boolean {
  return (
    Boolean(item.blocked_reason) ||
    item.running_processes.length > 0 ||
    item.needs_asset_selection
  );
}

function formatAffectedApps(list: UpdatePlanItem[]): string {
  if (list.length <= 3) {
    return `${list.length}개: ${list.map((i) => i.app_name).join(", ")}`;
  }
  return `${list.length}개: ${list
    .slice(0, 3)
    .map((i) => i.app_name)
    .join(", ")} 외 ${list.length - 3}개`;
}

function shortExcludeReason(item: UpdatePlanItem): string | null {
  if (item.running_processes.length > 0) {
    return `실행 중 (${item.running_processes.join(", ")})`;
  }
  if (item.blocked_reason) {
    return item.blocked_reason;
  }
  if (item.needs_asset_selection) {
    return "배포 파일 선택 필요";
  }
  return null;
}

function methodLabel(m: UpdateMethod): string {
  switch (m) {
    case "winget":
      return "winget 업데이트";
    case "github_installer":
      return "GitHub 설치 파일 실행 (설치 창 표시)";
    case "github_portable":
      return "GitHub 무설치 파일 교체 (백업 후 적용)";
  }
}

function verificationLabel(kind: string, detail: string | null): string {
  switch (kind) {
    case "github_digest":
      return "SHA-256 (GitHub 제공 해시)";
    case "checksum_file":
      return detail ? `SHA-256 (${detail})` : "SHA-256 체크섬 파일";
    default:
      return "검증 정보 없음";
  }
}

function outcomeMeta(outcome: HistoryOutcome): { label: string; color: string } {
  switch (outcome) {
    case "succeeded":
      return { label: "완료", color: "var(--a-accent)" };
    case "reboot_required":
      return { label: "재부팅 필요", color: "var(--a-recent)" };
    case "user_cancelled":
      return { label: "사용자가 취소함", color: "var(--a-ink-muted)" };
    case "needs_verification":
      return { label: "확인 불가", color: "var(--a-recent)" };
    case "rolled_back":
      return { label: "되돌림 완료", color: "var(--a-ink-muted)" };
    case "failed":
      return { label: "실패", color: "var(--a-check)" };
  }
}

function formatBytes(bytes: number | null | undefined): string {
  if (!bytes || bytes <= 0) return "크기 미확인";
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

function stageLabel(stage: string): string {
  switch (stage) {
    case "preflight":
      return "사전 점검";
    case "download":
      return "다운로드";
    case "verify":
      return "파일 검증";
    case "backup":
      return "기존 폴더 백업";
    case "apply":
      return "업데이트 적용";
    case "post_verify":
      return "설치 버전 재확인";
    default:
      return "처리 중";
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

  const titleText =
    stage === "confirm"
      ? "선택한 프로그램 업데이트 확인"
      : stage === "running"
        ? "업데이트 진행 중"
        : "업데이트 결과";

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
            실행 전에 각 항목의 방식, 받을 파일, 검증 방법, 되돌리기 가능 여부를 확인하세요.
          </p>
        )}
      </div>

      <div className="app-scroll min-h-0 flex-1 overflow-y-auto px-5 py-4">
        {stage === "confirm" && plan && (
          <div className="flex flex-col gap-4">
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
                  AppKeep이 관리자 권한으로 실행 중입니다. 일부 사용자 범위 프로그램은 winget에서 거부될 수 있으므로, AppKeep을 닫고 일반 권한으로 다시 열어 주세요.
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
                  전체 화면 앱(게임 등)이 감지되었습니다. 설치 창이 게임 위로 뜰 수 있습니다.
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
                    막힌 프로그램 {blockedActiveItems.length}개가 포함되어 있습니다. 이번 실행에서만 제외하고 진행할 수 있습니다.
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
                  막힌 {blockedActiveItems.length}개 제외하고 진행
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
                이번 실행에 포함된 프로그램이 없습니다. 아래에서 다시 포함하거나 창을 닫으세요.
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
                          aria-label={`${item.app_name} 이번에 제외`}
                          onClick={() => void onExcludeItems([item.app_id], overrides)}
                          className="h-7 shrink-0 cursor-pointer rounded px-2 disabled:opacity-50"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border)",
                            color: "var(--a-ink-muted)",
                          }}
                        >
                          이번에 제외
                        </button>
                      </div>
                    </div>

                    <dl
                      className="m-0 grid grid-cols-[108px_minmax(0,1fr)] gap-x-3 gap-y-1.5"
                      style={{ fontSize: 13 }}
                    >
                      <dt style={{ color: "var(--a-ink-subtle)" }}>방식</dt>
                      <dd className="m-0">{methodLabel(item.method)}</dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>업데이트 구분</dt>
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
                                <span>{RISK_TIER_LABEL[riskInfo.tier]}</span>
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
                                  직접 지정
                                </span>
                              )}
                              <span style={{ color: "var(--a-ink-muted)" }}>
                                {riskInfo.reason}
                              </span>
                            </>
                          );
                        })()}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>대상 · 파일</dt>
                      <dd className="m-0 break-all">
                        {item.method === "winget"
                          ? `${item.winget_id ?? "미확인"}${item.winget_source ? ` (출처: ${item.winget_source})` : ""}`
                          : item.selected_asset
                            ? `${item.selected_asset.name} (${formatBytes(item.selected_asset.size)})`
                            : "적합한 파일 없음"}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>검증 방법</dt>
                      <dd
                        className="m-0"
                        style={{
                          color:
                            item.verification.kind === "none"
                              ? "var(--a-check)"
                              : "var(--a-ink)",
                        }}
                      >
                        {verificationLabel(
                          item.verification.kind,
                          item.verification.checksum_asset_name,
                        )}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>관리자 권한</dt>
                      <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                        {item.requires_admin ? "필요할 수 있음 (설치 창 확인)" : "일반 권한"}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>실행 중 여부</dt>
                      <dd className="m-0">
                        {isRunning ? (
                          <span
                            className="font-medium"
                            style={{ color: "var(--a-check)" }}
                          >
                            실행 중 ({item.running_processes.join(", ")}) — 직접 닫은 뒤 다시 확인하세요
                          </span>
                        ) : (
                          <span style={{ color: "var(--a-ink-muted)" }}>실행 중 아님</span>
                        )}
                      </dd>

                      <dt style={{ color: "var(--a-ink-subtle)" }}>되돌리기</dt>
                      <dd className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                        {item.can_rollback
                          ? "가능 (기존 폴더 백업 후 교체)"
                          : "보장되지 않음 (설치형·winget)"}
                      </dd>
                    </dl>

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
                            ? "받을 파일을 직접 선택해 주세요"
                            : "다른 배포 파일 선택"}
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
                              {c.name} ({formatBytes(c.size)} · {c.reason})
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
                          <span>{item.blocked_reason}</span>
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
                            <span>릴리스 페이지 열기</span>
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
                        <span>{item.asset_version_warning}</span>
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
                        <span>{item.installer_format_warning}</span>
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
                        <span>저장소 소유자 변경됨: {item.owner_change_detail}</span>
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
                          새로 나온 릴리스입니다 (출시 후 {item.release_age_days ?? 0}일 경과).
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
                          <span>{item.modified_warning}</span>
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
                          <span>덮어쓰지 않음으로 보호</span>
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
                <div className="font-semibold">실행 전 추가 확인</div>
                {hasRecent && (
                  <label className="flex cursor-pointer items-start gap-2">
                    <input
                      type="checkbox"
                      checked={allowRecent}
                      onChange={(e) => setAllowRecent(e.target.checked)}
                      className="mt-0.5"
                    />
                    <span>
                      최소 경과일 미만(새로 나옴) 릴리스임을 확인했습니다 ({formatAffectedApps(recentItems)}).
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
                      저장소 소유자가 변경된 사실을 확인했습니다 ({formatAffectedApps(ownerChangedItems)}).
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
                      배포 파일 이름의 버전이 릴리스 버전과 다른 사실을 확인했습니다 ({formatAffectedApps(versionMismatchItems)}).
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
                      SHA-256 검증 정보가 없는 파일임을 확인했으며 계속 진행합니다 ({formatAffectedApps(unverifiedItems)}).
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
                      보호된 프로그램을 이번 한 번만 덮어쓰도록 허용합니다 ({formatAffectedApps(protectedItems)}).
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
                  이번 실행에서 제외함 ({excludedItems.length}개 · 설정에 저장되지 않음)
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
                          aria-label={`${ex.app_name} 다시 포함`}
                          onClick={() => void onIncludeItem(ex.app_id, overrides)}
                          className="h-7 shrink-0 cursor-pointer rounded px-2.5 font-medium disabled:opacity-50"
                          style={{
                            fontSize: 12,
                            backgroundColor: "var(--a-surface)",
                            border: "1px solid var(--a-border-strong)",
                            color: "var(--a-ink)",
                          }}
                        >
                          다시 포함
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
                  {progress?.app_name ?? "준비 중"}
                </div>
                <div style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
                  {progress ? `${stageLabel(progress.stage)} · ${progress.message}` : "작업을 시작하는 중..."}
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
                {progress?.cancellable ? "취소 가능 단계" : "적용 중 · 취소 불가"}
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
              완료 {runResult.succeeded} · 재부팅 필요 {runResult.reboot_required} · 취소{" "}
              {runResult.user_cancelled} · 확인 불가 {runResult.needs_verification} · 실패{" "}
              {runResult.failed}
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
                {runResult.history_warnings?.map((w) => (
                  <div key={w} className="inline-flex items-start gap-2">
                    <AlertTriangle
                      aria-hidden="true"
                      size={14}
                      className="mt-0.5 shrink-0"
                      style={{ color: "var(--a-recent)" }}
                    />
                    <span>{w}</span>
                  </div>
                ))}
              </div>
            )}

            <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
              {runResult.results.map((r) => {
                const meta = outcomeMeta(r.outcome);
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
                          되돌리기
                        </button>
                      )}
                    </div>
                    <div style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>{r.reason}</div>
                    {r.next_action && (
                      <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        다음 조치: {r.next_action}
                      </div>
                    )}
                    {r.verified_version && (
                      <div className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        확인된 버전: {formatDisplayVersionForUi(r.verified_version)}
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
                        <div className="font-medium">기존 설정 파일 유지됨</div>
                        {r.preserved_config_files?.map((cfg) => (
                          <div key={cfg.relative_path} className="break-all" style={{ color: "var(--a-ink-muted)" }}>
                            {cfg.relative_path} · 새 기본 파일: {cfg.new_default_path}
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
              <span>다시 확인</span>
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
                닫기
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
                {busy ? "준비 중..." : `선택한 ${items.length}개 업데이트 실행`}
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
              {progress?.cancellable ? "취소" : "취소 불가"}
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
              닫기
            </button>
          )}
        </div>
      </div>
    </dialog>
  );
}
