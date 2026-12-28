/**
 * @file UpdateResult.tsx
 * @brief 업데이트 결과: 요약 · 이어서 할 일 · 프로그램별 결과와 다음 조치
 */
import { useState, type ReactNode } from "react";
import { AlertTriangle, CheckCircle2, RotateCcw, RotateCw, Shield, XCircle } from "lucide-react";
import { reopenApp } from "../api.ts";
import { formatDisplayVersionForUi, outcomeLabel } from "../format.ts";
import { errorText, messageText, outcomeText, t } from "../i18n.ts";
import type { AppEntry, UpdateItemResult, UpdateRunSummary } from "../types.ts";
import {
  leftoverFolder,
  notStartedForAdmin,
  previousEntry,
  resultCounts,
  rollbackOf,
  stoppedServices,
  unnamedServices,
  type ResultKind,
  type Rollbacks,
  type RollbackState,
} from "../updateRun.ts";
import { CopyCommand } from "./CopyCommand.tsx";
import { ActionButton, Banner, MoreList, NameLinks, OpenFolderButton, PathText } from "./DialogParts.tsx";
import { FailureDetails } from "./FlowParts.tsx";
import { ProblemActions } from "./ProblemActions.tsx";

interface UpdateResultProps {
  run: UpdateRunSummary;
  busy: boolean;
  /** 관리자 권한 항목을 먼저 실행하느라 남겨 둔 항목 */
  restIds: string[];
  retryIds: string[];
  /** 업데이트하려고 닫은 프로그램 가운데 다시 열 수 있는 것 */
  reopenable: string[];
  onReopened: (appId: string) => void;
  adminBanner: ReactNode;
  onRollback: (appId: string, backupId?: string) => Promise<void>;
  rollbacks: Rollbacks;
  onResume: (appIds: string[]) => Promise<void>;
  reportsOpen: boolean;
  onDiagnose: (appId: string) => void;
  apps: readonly AppEntry[];
  onUninstall: (app: AppEntry) => void;
}

const cardId = (appId: string) => `update-result-${appId}`;
const showCard = (appId: string) => {
  const card = document.getElementById(cardId(appId));
  card?.scrollIntoView({ block: "center" });
  card?.focus({ preventScroll: true });
};

const NEEDS_ATTENTION: ResultKind[] = ["failed", "service_check", "admin_required", "needs_verification", "reboot_required"];

export function UpdateResult({
  run,
  busy,
  restIds,
  retryIds,
  reopenable,
  onReopened,
  adminBanner,
  onRollback,
  rollbacks,
  onResume,
  reportsOpen,
  onDiagnose,
  apps,
  onUninstall,
}: UpdateResultProps) {
  const [reopenError, setReopenError] = useState<string | null>(null);
  const removed = run.results.filter((r) => r.install_state === "removed");
  const notRun = run.not_run ?? [];
  const reboot = run.results.filter((r) => r.outcome === "reboot_required");
  const services = run.results.filter((r) => stoppedServices(r).length > 0);
  const closed = run.results.filter((r) => reopenable.includes(r.app_id) && r.install_state !== "removed");
  const resume = (ids: string[], label: string) => (
    <ActionButton disabled={busy} onClick={() => void onResume(ids)}>
      {label}
    </ActionButton>
  );
  return (
    <div className="flex flex-col gap-4">
      <ul
        data-testid="result-summary"
        className="tabular-nums m-0 flex list-none flex-wrap gap-x-4 gap-y-1 rounded-md px-3.5 py-2.5"
        style={{ backgroundColor: "var(--a-surface-subtle)", border: "1px solid var(--a-border)", fontSize: 13 }}
      >
        {resultCounts(run, rollbacks).map(([kind, count]) => (
          <li
            key={kind}
            data-kind={kind}
            style={count > 0 && NEEDS_ATTENTION.includes(kind) ? { color: kind === "failed" ? "var(--a-check)" : "var(--a-recent)", fontWeight: 600 } : undefined}
          >
            {t("update.finished_count", { outcome: t(`outcome.${kind}`), count })}
          </li>
        ))}
      </ul>

      {removed.length > 0 && (
        <div
          role="alert"
          data-testid="removed-banner"
          className="flex items-start gap-2.5 rounded-md px-3.5 py-3"
          style={{ backgroundColor: "var(--a-error-bg)", border: "2px solid var(--a-check)", fontSize: 14 }}
        >
          <XCircle aria-hidden="true" size={18} className="mt-0.5 shrink-0" style={{ color: "var(--a-check)" }} />
          <div className="min-w-0 break-words">
            <strong>
              {t("update.removed_title", { count: removed.length, names: removed.map((r) => r.app_name).join(", ") })}
            </strong>
            <div className="mt-0.5" style={{ fontSize: 13 }}>
              {t("update.removed_hint")}
            </div>
          </div>
        </div>
      )}

      {reboot.length > 0 && (
        <Banner role="status" data-testid="reboot-banner" icon={<RotateCw aria-hidden="true" size={15} />}>
          <strong>{t("update.reboot_banner", { count: reboot.length })}</strong> <NameLinks apps={reboot} onShow={showCard} />
        </Banner>
      )}

      {services.length > 0 && (
        <Banner role="status" data-testid="service-banner">
          <strong>{t("update.service_banner", { count: services.length })}</strong> <NameLinks apps={services} onShow={showCard} />
        </Banner>
      )}

      {(run.refresh_error || reopenError) && (
        <Banner role="alert">
          {run.refresh_error && <div>{messageText(run.refresh_error_i18n, run.refresh_error)}</div>}
          {reopenError && <div>{reopenError}</div>}
        </Banner>
      )}

      {notRun.length > 0 && (
        <Banner
          tone="plain"
          icon={null}
          data-testid="not-run"
          actions={resume(
            notRun.map((n) => n.app_id),
            t("update.resume", { count: notRun.length }),
          )}
        >
          <div className="font-semibold">{t("update.not_run_title", { count: notRun.length })}</div>
          <div className="mt-0.5" style={{ color: "var(--a-ink-muted)" }}>
            {notRun.map((n) => n.app_name).join(", ")}
          </div>
          {notRun[0].reason === "network_lost" && <div className="mt-1">{t("update.not_run_network")}</div>}
        </Banner>
      )}

      {adminBanner}

      {restIds.length > 0 && (
        <Banner tone="plain" icon={null} data-testid="rest-items" actions={resume(restIds, t("update.resume", { count: restIds.length }))}>
          {t("update.rest_title", { count: restIds.length })}
        </Banner>
      )}

      {retryIds.length > 0 && (
        <Banner
          tone="plain"
          icon={null}
          data-testid="retry-failed"
          actions={resume(retryIds, t("update.retry_failed", { count: retryIds.length }))}
        >
          {/* 백신이 막은 항목처럼 다시 해도 소용없는 실패가 있으면 전체 실패 수를 함께 적는다. */}
          {run.results.some((r) => r.retry_recommended === false && r.outcome === "failed")
            ? t("update.failed_title_partly", { total: run.results.filter((r) => r.outcome === "failed" && !notStartedForAdmin(r)).length, count: retryIds.length })
            : removed.length > 0
              ? t("update.failed_title_without_removed", { total: retryIds.length + removed.length, removed: removed.length, count: retryIds.length })
              : t("update.failed_title", { count: retryIds.length })}
        </Banner>
      )}

      {closed.length > 0 && (
        <Banner tone="plain" icon={null} data-testid="closed-apps">
          {t("update.closed_apps", { count: closed.length })} <NameLinks apps={closed} onShow={showCard} />
        </Banner>
      )}

      {(run.history_warnings?.length ?? 0) > 0 && (
        <Banner role="alert">
          {run.history_warnings?.map((w, i) => <div key={w}>{messageText(run.history_warnings_i18n?.[i], w)}</div>)}
        </Banner>
      )}

      <ul className="m-0 flex list-none flex-col gap-2.5 p-0">
        {run.results.map((r) => (
          <ResultCard
            key={`${r.app_id}-${r.outcome}`}
            result={r}
            busy={busy}
            onReopen={
              closed.includes(r)
                ? () => {
                    onReopened(r.app_id);
                    reopenApp(r.app_id).catch((err) => setReopenError(errorText(err)));
                  }
                : null
            }
            onRollback={onRollback}
            rollback={rollbackOf(r, rollbacks)}
            reportsOpen={reportsOpen}
            onDiagnose={onDiagnose}
            previous={previousEntry(r, apps)}
            onUninstall={onUninstall}
          />
        ))}
      </ul>
    </div>
  );
}

function ResultCard({
  result: r,
  busy,
  onReopen,
  onRollback,
  rollback,
  reportsOpen,
  onDiagnose,
  previous,
  onUninstall,
}: Pick<UpdateResultProps, "busy" | "onRollback" | "reportsOpen" | "onDiagnose" | "onUninstall"> & {
  result: UpdateItemResult;
  onReopen: (() => void) | null;
  rollback: RollbackState | undefined;
  previous: AppEntry | null;
}) {
  const needsAdmin = notStartedForAdmin(r);
  const stopped = stoppedServices(r);
  const { label, color } = rollback
    ? { label: t(rollback === "done" ? "outcome.rolled_back" : "outcome.rolling_back"), color: "var(--a-ink-muted)" }
    : needsAdmin
      ? { label: t("outcome.admin_required"), color: "var(--a-recent)" }
      : r.install_state === "removed"
        ? { label: t("install_state.removed"), color: "var(--a-check)" }
        : outcomeLabel(r.outcome);
  const Icon = rollback ? RotateCcw : needsAdmin ? Shield : r.outcome === "succeeded" ? CheckCircle2 : r.outcome === "failed" ? XCircle : AlertTriangle;
  return (
    <li
      id={cardId(r.app_id)}
      tabIndex={-1}
      className="flex flex-col gap-1.5 rounded-md p-3.5"
      style={{
        backgroundColor: "var(--a-bg)",
        border: `1px solid ${r.install_state === "removed" ? "var(--a-check)" : "var(--a-border)"}`,
      }}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 font-semibold" style={{ fontSize: 14 }}>
          <Icon aria-hidden="true" size={16} className="shrink-0" style={{ color }} />
          <span className="min-w-0 break-words">{r.app_name}</span>
          <span role="status" data-testid="result-label" style={{ fontSize: 12, color }}>
            {label}
          </span>
          {stopped.length > 0 && (
            <span data-testid="service-label" className="inline-flex items-center gap-1" style={{ fontSize: 12, color: "var(--a-recent)" }}>
              <AlertTriangle aria-hidden="true" size={13} />
              {t("outcome.service_check")}
            </span>
          )}
        </div>
        {onReopen && (
          <ActionButton small onClick={onReopen}>
            {t("close.reopen")}
          </ActionButton>
        )}
        {r.can_rollback && r.backup_id && !rollback && (
          <ActionButton small disabled={busy} onClick={() => void onRollback(r.app_id, r.backup_id!)}>
            {t("common.roll_back")}
          </ActionButton>
        )}
      </div>
      <div style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
        {rollback === "done" ? t("flash.rolled_back") : outcomeText(r.reason_i18n, r.reason)}
      </div>
      {/* 되돌린 뒤에는 업데이트의 결과와 다음 조치가 더 맞지 않는다. */}
      {rollback !== "done" && <ResultDetails result={r} reportsOpen={reportsOpen} onDiagnose={onDiagnose} />}
      {/* 기존 항목은 저절로 지우지 않는다. 삭제 창에서 확인한 뒤에만 지운다. */}
      {previous && (
        <ActionButton
          small
          data-testid="remove-previous"
          className="self-start"
          disabled={busy}
          aria-label={t("update.remove_previous_label", { name: r.app_name })}
          onClick={() => onUninstall(previous)}
        >
          {t("update.remove_previous")}
        </ActionButton>
      )}
    </li>
  );
}

function ResultDetails({ result: r, reportsOpen, onDiagnose }: Pick<UpdateResultProps, "reportsOpen" | "onDiagnose"> & { result: UpdateItemResult }) {
  const needsAdmin = notStartedForAdmin(r);
  const stopped = stoppedServices(r);
  const folder = leftoverFolder(r.next_action_i18n);
  const services = unnamedServices(r);
  return (
    <>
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
          <div key={s.name} data-testid="service-warning" style={{ fontSize: 13 }}>
            <div className="font-medium break-words" style={{ color: "var(--a-check)" }}>
              {messageText(s.warning_i18n, s.warning)}
            </div>
            {s.restore === "not_started" && <CopyCommand command={`sc start ${s.name}`} />}
          </div>
        ))}
      {services && (
        <div data-testid="blocking-service" className="break-words" style={{ fontSize: 13 }}>
          {t("update.blocking_service", { service: services })}
        </div>
      )}
      {r.failure && <FailureDetails failure={r.failure} reason={r.reason_i18n} next={r.next_action_i18n} />}
      {r.next_action && (
        <div style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
          {t("common.next_action", { action: messageText(r.next_action_i18n, r.next_action) })}
        </div>
      )}
      {folder && <OpenFolderButton appId={r.app_id} leftover />}
      {r.reinstall_command && (
        <div style={{ fontSize: 13 }}>
          <CopyCommand command={r.reinstall_command} />
        </div>
      )}
      {((r.outcome === "failed" && !needsAdmin) || r.outcome === "needs_verification" || stopped.length > 0) && (
        <ProblemActions
          appId={r.app_id}
          code={r.reason_i18n?.code ?? r.block_code ?? undefined}
          reportsOpen={reportsOpen}
          onDiagnose={onDiagnose}
        />
      )}
      {r.verified_version && r.reason_i18n?.code !== "result_installed_own_version" && (
        <div className="tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
          {t("update.verified_version", { version: formatDisplayVersionForUi(r.verified_version) })}
        </div>
      )}
      {(r.preserved_config_files?.length ?? 0) > 0 && (
        <FileNote title={t("update.config_kept")}>
          {r.preserved_config_files!.map((cfg) => (
            <li key={cfg.relative_path}>
              <PathText path={cfg.relative_path} /> · <PathText path={t("update.config_new_default", { path: cfg.new_default_path })} />
            </li>
          ))}
        </FileNote>
      )}
      {(r.leftover_files?.length ?? 0) > 0 && (
        <FileNote
          testId="leftover-files"
          title={t("update.leftover_files", { count: r.leftover_files!.length })}
          action={<OpenFolderButton appId={r.app_id} leftover={false} />}
        >
          {r.leftover_files!.map((file) => (
            <li key={file}>
              <PathText path={file} />
            </li>
          ))}
        </FileNote>
      )}
    </>
  );
}

function FileNote({ title, action, children, testId }: { title: string; action?: ReactNode; children: ReactNode[]; testId?: string }) {
  return (
    <div
      data-testid={testId}
      className="flex flex-col gap-1 rounded px-2.5 py-2"
      style={{ fontSize: 12, backgroundColor: "var(--a-surface-subtle)", border: "1px solid var(--a-border)" }}
    >
      <div className="font-medium">{title}</div>
      <MoreList aria-label={title} style={{ color: "var(--a-ink-muted)" }}>
        {children}
      </MoreList>
      {action}
    </div>
  );
}
