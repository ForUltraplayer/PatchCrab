/**
 * @file UninstallDialog.tsx
 * @brief 프로그램 하나의 삭제 내용 확인 · 진행 · 결과 대화상자
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, Trash2 } from "lucide-react";
import { loadUninstallPlan, stopUninstallWait } from "../api.ts";
import { formatVersionForUi, outcomeLabel } from "../format.ts";
import { currentLanguage, errorText, messageText, t } from "../i18n.ts";
import { isSystemManager } from "../selection.ts";
import type { AppEntry, AutostartEntry, UninstallPlan, UninstallResult } from "../types.ts";
import { CloseControl, useCloser } from "./CloseRunning.tsx";
import { CopyCommand } from "./CopyCommand.tsx";
import { ProblemActions } from "./ProblemActions.tsx";

function formatSize(bytes: number): string {
  const megabytes = bytes / (1024 * 1024);
  return megabytes >= 1
    ? `${megabytes.toLocaleString(currentLanguage(), { maximumFractionDigits: 1 })} MB`
    : `${Math.max(1, Math.round(bytes / 1024)).toLocaleString(currentLanguage())} KB`;
}

function Notice({ children }: { children: React.ReactNode }) {
  return (
    <div
      className="flex items-start gap-2 rounded-md px-3 py-2"
      style={{ backgroundColor: "var(--a-banner-bg)", border: "1px solid var(--a-banner-border)" }}
    >
      <AlertTriangle
        aria-hidden="true"
        size={14}
        className="mt-0.5 shrink-0"
        style={{ color: "var(--a-recent)" }}
      />
      <div className="min-w-0 break-words">{children}</div>
    </div>
  );
}

function AutostartList({ entries }: { entries: AutostartEntry[] }) {
  return (
    <ul className="m-0 mt-1 list-none p-0" style={{ fontSize: 12 }}>
      {entries.map((entry) => (
        <li key={`${entry.kind}:${entry.name}`} className="break-all">
          {t(`autostart.${entry.kind}`)}: {entry.name}
        </li>
      ))}
    </ul>
  );
}

function PlanDetails({ plan }: { plan: UninstallPlan }) {
  const label = { color: "var(--a-ink-subtle)" };
  return (
    <dl className="m-0 grid grid-cols-[96px_minmax(0,1fr)] gap-x-3 gap-y-1.5">
      <dt style={label}>{t("uninstall.location")}</dt>
      <dd className="m-0 break-all">{plan.target_path ?? plan.location ?? t("unknown")}</dd>
      {plan.method && (
        <>
          <dt style={label}>{t("uninstall.method")}</dt>
          <dd className="m-0">{t(`uninstall_method.${plan.method}`)}</dd>
        </>
      )}
      {plan.command && plan.method !== "tool_command" && (
        <>
          <dt style={label}>{t("uninstall.command")}</dt>
          <dd className="m-0 break-all" style={{ fontFamily: "Consolas, monospace", fontSize: 12 }}>
            {plan.command}
          </dd>
        </>
      )}
      {plan.file_count > 0 && (
        <>
          <dt style={label}>{t("uninstall.files")}</dt>
          <dd className="m-0">
            <span className="tabular-nums">
              {t("uninstall.file_count", { count: plan.file_count, size: formatSize(plan.total_bytes) })}
            </span>
            <details>
              <summary className="cursor-pointer" style={{ fontSize: 12, color: "var(--a-accent)" }}>
                {t("uninstall.show_files")}
              </summary>
              <ul
                className="app-scroll m-0 mt-1 max-h-32 list-none overflow-y-auto p-0"
                style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
              >
                {plan.files.map((file) => (
                  <li key={file} className="break-all">
                    {file}
                  </li>
                ))}
                {plan.file_count > plan.files.length && (
                  <li>{t("uninstall.more_files", { count: plan.file_count - plan.files.length })}</li>
                )}
              </ul>
            </details>
          </dd>
        </>
      )}
      {!plan.block_code && (
        <>
          <dt style={label}>{t("uninstall.undo")}</dt>
          <dd className="m-0">
            {plan.can_restore ? t("uninstall.can_restore") : t("uninstall.cannot_restore")}
          </dd>
        </>
      )}
    </dl>
  );
}

/** 상세 맨 아래의 삭제 단추. 삭제할 수 없으면 누르기 전에 이유를 표시한다. */
export function UninstallAction({ app, busy, onOpen }: { app: AppEntry; busy: boolean; onOpen: () => void }) {
  const [preview, setPreview] = useState<UninstallPlan | null>(null);

  useEffect(() => {
    let active = true;
    setPreview(null);
    // 화살표 키로 빠르게 지나가는 항목까지 조회하지 않는다.
    const timer = window.setTimeout(() => {
      loadUninstallPlan(app.id, false)
        .then((plan) => active && setPreview(plan))
        .catch(() => {
          // 확인하지 못해도 대화상자를 열면 이유를 볼 수 있다.
        });
    }, 200);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [app.id, app.installed_version_raw]);

  const blocked = preview && preview.method !== "tool_command" ? preview.blocked_reason : null;
  return (
    <section
      aria-label={t("uninstall.section")}
      className="mt-5 pt-4"
      style={{ borderTop: "1px solid var(--a-border)", fontSize: 13 }}
    >
      <button
        type="button"
        disabled={busy || Boolean(blocked)}
        aria-describedby={blocked ? "uninstall-blocked" : undefined}
        onClick={onOpen}
        className="ak-transition inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md px-2.5 disabled:cursor-not-allowed disabled:opacity-50"
        style={{
          fontSize: 13,
          backgroundColor: "transparent",
          border: "1px solid var(--a-border)",
          color: "var(--a-check)",
        }}
      >
        <Trash2 aria-hidden="true" size={13} />
        <span>{t("action.uninstall")}</span>
      </button>
      {blocked && (
        <p id="uninstall-blocked" className="m-0 mt-1.5" style={{ color: "var(--a-ink-muted)" }}>
          {messageText(preview?.blocked_reason_i18n, blocked)}
        </p>
      )}
    </section>
  );
}

export function UninstallDialog({
  app,
  onClose,
  onExecute,
  reportsOpen,
  onDiagnose,
}: {
  app: AppEntry | null;
  onClose: () => void;
  /** 삭제가 끝난 뒤 다시 읽은 목록은 호출한 쪽에서 반영한다. */
  onExecute: (app: AppEntry, planId: string) => Promise<UninstallResult>;
  reportsOpen: boolean;
  onDiagnose: (appId: string) => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [plan, setPlan] = useState<UninstallPlan | null>(null);
  const [result, setResult] = useState<UninstallResult | null>(null);
  const [running, setRunning] = useState(false);
  /** 화면이 다시 그려지기 전에 연속으로 눌러도 한 번만 실행한다. */
  const startedRef = useRef(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async (appId: string) => {
    setPlan(null);
    setError(null);
    try {
      setPlan(await loadUninstallPlan(appId, true));
    } catch (err) {
      setError(errorText(err));
    }
  }, []);

  const closer = useCloser(false, () => {
    if (app) void load(app.id);
  });

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (app) {
      setResult(null);
      closer.reset();
      if (!dialog.open) dialog.showModal();
      void load(app.id);
    } else if (dialog.open) {
      dialog.close();
    }
  }, [app, load]);

  const start = async () => {
    if (!app || !plan || startedRef.current) return;
    startedRef.current = true;
    setRunning(true);
    setError(null);
    try {
      setResult(await onExecute(app, plan.plan_id));
    } catch (err) {
      setError(errorText(err));
    } finally {
      startedRef.current = false;
      setRunning(false);
    }
  };

  const outcome = result && outcomeLabel(result.outcome);
  const method = plan?.method;
  const startLabel =
    plan && !plan.block_code && method && method !== "tool_command" ? t(`uninstall.start.${method}`) : null;
  // 배포판의 관리자가 지우는 동안에는 기다리기를 멈춰도 바뀌는 것이 없다.
  const canStopWaiting = !isSystemManager(method);
  const isOpenNow = (plan?.running_processes.length ?? 0) > 0;
  return (
    <dialog
      ref={ref}
      aria-labelledby="uninstall-title"
      onCancel={(e) => {
        // 제거 프로그램이 실행 중일 때 닫으면 결과를 볼 수 없다.
        if (running) e.preventDefault();
      }}
      onClose={() => {
        if (app && closer.views[app.id]?.step === "closing") closer.stop(app.id, false);
        onClose();
      }}
      className="w-full max-w-lg rounded-lg p-5"
      style={{
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
        fontSize: 13,
        overscrollBehavior: "contain",
      }}
    >
      <h1 id="uninstall-title" className="m-0 font-semibold" style={{ fontSize: 16 }}>
        {result ? t("uninstall.title_result") : t("uninstall.title")}
      </h1>
      <p className="m-0 mt-1 mb-3 break-words" style={{ fontSize: 14 }}>
        <strong>{app?.name}</strong>{" "}
        <span className="tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
          {formatVersionForUi(app?.installed_version_raw, app?.installed_version_display)}
        </span>
      </p>

      <div className="flex flex-col gap-3">
        {result && outcome ? (
          <div role="status" className="flex flex-col gap-2">
            <p className="m-0">
              <strong style={{ color: outcome.color }}>{outcome.label}</strong>{" "}
              {messageText(result.reason_i18n, result.reason)}
            </p>
            {result.next_action && (
              <p className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                {t("common.next_action", {
                  action: messageText(result.next_action_i18n, result.next_action),
                })}
              </p>
            )}
            {result.remaining_autostart.length > 0 && (
              <Notice>
                {t("uninstall.autostart_left", { count: result.remaining_autostart.length })}
                <AutostartList entries={result.remaining_autostart} />
              </Notice>
            )}
            {result.history_warning && (
              <Notice>{messageText(result.history_warning_i18n, result.history_warning)}</Notice>
            )}
            {app && (result.outcome === "failed" || result.outcome === "needs_verification") && (
              <ProblemActions
                appId={app.id}
                code={result.reason_i18n?.code}
                reportsOpen={reportsOpen}
                onDiagnose={onDiagnose}
              />
            )}
          </div>
        ) : running ? (
          <div role="status" className="flex flex-col gap-2">
            <progress className="ak-progress h-1.5 w-full" aria-label={t("uninstall.title")} />
            <p className="m-0">{t("uninstall.in_progress")}</p>
            {canStopWaiting && (
              <p className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                {t("uninstall.stop_hint")}
              </p>
            )}
          </div>
        ) : plan ? (
          <>
            <PlanDetails plan={plan} />
            {plan.method === "tool_command" && plan.command ? (
              <div>
                <p className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                  {t("uninstall.tool_hint")}
                </p>
                <CopyCommand command={plan.command} />
              </div>
            ) : plan.blocked_reason ? (
              <Notice>{messageText(plan.blocked_reason_i18n, plan.blocked_reason)}</Notice>
            ) : (
              <>
                {isOpenNow && (
                  <Notice>
                    <div className="flex flex-col gap-1.5">
                      <span>{t("uninstall.running", { processes: plan.running_processes.join(", ") })}</span>
                      <CloseControl target={plan} closer={closer} label={t("close.before_uninstall")} />
                    </div>
                  </Notice>
                )}
                {plan.running_unknown && <Notice>{t("update.running_unknown")}</Notice>}
                {(plan.also_removed?.length ?? 0) > 0 && (
                  <Notice>
                    {t("uninstall.also_removed", { count: plan.also_removed!.length, names: plan.also_removed!.join(", ") })}
                  </Notice>
                )}
                {plan.other_programs.length > 0 && (
                  <Notice>{t("uninstall.other_programs", { files: plan.other_programs.join(", ") })}</Notice>
                )}
                {plan.autostart.length > 0 && (
                  <Notice>
                    {t("uninstall.autostart", { count: plan.autostart.length })}
                    <AutostartList entries={plan.autostart} />
                  </Notice>
                )}
                <p className="m-0" style={{ color: "var(--a-ink-muted)" }}>
                  {t("uninstall.leftovers")}
                  {plan.requires_admin && ` ${t("uninstall.admin")}`}
                </p>
              </>
            )}
          </>
        ) : (
          !error && <p role="status" className="m-0">{t("uninstall.loading")}</p>
        )}
        {error && (
          <p role="alert" className="m-0 break-words" style={{ color: "var(--a-check)" }}>
            {error}
          </p>
        )}
      </div>

      <div className="mt-4 flex flex-wrap justify-end gap-2">
        {!result && app && (isOpenNow || error) && (
          <button
            type="button"
            disabled={running}
            onClick={() => void load(app.id)}
            className="h-8 cursor-pointer rounded-md px-3 disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-surface)",
              border: "1px solid var(--a-border)",
              color: "var(--a-ink)",
            }}
          >
            {t("uninstall.recheck")}
          </button>
        )}
        <button
          type="button"
          autoFocus
          disabled={running && !canStopWaiting}
          onClick={() => (running ? void stopUninstallWait() : ref.current?.close())}
          className="h-8 cursor-pointer rounded-md px-3 disabled:opacity-50"
          style={{
            fontSize: 13,
            backgroundColor: "var(--a-surface)",
            border: "1px solid var(--a-border)",
            color: "var(--a-ink)",
          }}
        >
          {running ? t("uninstall.stop_waiting") : result || !startLabel ? t("common.close") : t("common.cancel")}
        </button>
        {!result && startLabel && (
          <button
            type="button"
            disabled={running || isOpenNow}
            onClick={() => void start()}
            className="h-8 cursor-pointer rounded-md px-3 font-medium disabled:cursor-not-allowed disabled:opacity-50"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-check)",
              color: "var(--a-surface)",
              border: 0,
            }}
          >
            {startLabel}
          </button>
        )}
      </div>
    </dialog>
  );
}
