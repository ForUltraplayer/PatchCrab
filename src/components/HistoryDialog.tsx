/**
 * @file HistoryDialog.tsx
 * @brief 업데이트·되돌리기 기록 조회 및 무설치 백업 복원 대화상자
 */
import { useEffect, useRef } from "react";
import { RotateCcw } from "lucide-react";
import { formatDateTime, formatDisplayVersionForUi, outcomeLabel } from "../format.ts";
import { messageText, t } from "../i18n.ts";
import type { BackupRecord, HistoryRecord } from "../types.ts";

interface HistoryDialogProps {
  open: boolean;
  entries: HistoryRecord[];
  backupsByApp: Record<string, BackupRecord[]>;
  busy: boolean;
  /** 창 뒤의 본문 오류 띠는 가려지므로 창 안에도 표시한다. */
  error: string | null;
  onDismissError: () => void;
  onClose: () => void;
  onRollback: (appId: string, backupId: string) => Promise<void>;
}

export function HistoryDialog({
  open,
  entries,
  backupsByApp,
  busy,
  error,
  onDismissError,
  onClose,
  onRollback,
}: HistoryDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open) {
      if (!dialog.open) {
        dialog.showModal();
        titleRef.current?.focus();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open]);

  return (
    <dialog
      ref={ref}
      aria-labelledby="history-dialog-title"
      onClose={onClose}
      className="m-auto w-[min(860px,95vw)] max-h-[84vh] flex-col rounded-lg p-0"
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
          id="history-dialog-title"
          tabIndex={-1}
          className="m-0 font-semibold"
          style={{ fontSize: 16, outline: "none" }}
        >
          {t("history.title")}
        </h1>
        <p className="m-0 mt-1" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
          {t("history.hint")}
        </p>
      </div>

      {error && (
        <div
          role="alert"
          data-testid="history-error"
          className="flex shrink-0 items-start justify-between gap-3 px-5 py-2.5"
          style={{
            backgroundColor: "var(--a-error-bg)",
            borderBottom: "1px solid var(--a-error-border)",
            fontSize: 13,
          }}
        >
          <span className="min-w-0 break-words">{error}</span>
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

      <div className="app-scroll min-h-0 flex-auto overflow-y-auto px-5 py-3">
        {entries.length === 0 ? (
          <div
            className="flex h-36 items-center justify-center"
            style={{ fontSize: 14, color: "var(--a-ink-muted)" }}
          >
            {t("history.empty")}
          </div>
        ) : (
          <ul className="m-0 list-none p-0">
            {entries.map((entry) => {
              const meta = outcomeLabel(entry.outcome);
              const latestActiveBackupId = backupsByApp[entry.app_id]?.[0]?.backup_id ?? null;
              const canRollbackThis =
                Boolean(entry.backup_id) && entry.backup_id === latestActiveBackupId;
              return (
                <li
                  key={entry.history_id}
                  className="flex flex-wrap items-start justify-between gap-3 py-3"
                  style={{ borderBottom: "1px solid var(--a-border)" }}
                >
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-semibold" style={{ fontSize: 13 }}>
                        {entry.app_name}
                      </span>
                      <span
                        className="font-medium"
                        style={{ fontSize: 12, color: meta.color }}
                      >
                        {meta.label}
                      </span>
                      <span
                        className="tabular-nums"
                        style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                      >
                        {formatDateTime(entry.timestamp)}
                      </span>
                    </div>
                    <div
                      className="tabular-nums break-all"
                      style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                    >
                      {entry.from_version ? formatDisplayVersionForUi(entry.from_version) : "—"} →{" "}
                      {entry.to_version ? formatDisplayVersionForUi(entry.to_version) : "—"}
                      {entry.artifact_name ? ` · ${entry.artifact_name}` : ""}
                    </div>
                    <div style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
                      {messageText(entry.message_i18n, entry.message)}
                    </div>
                    {entry.install_state && (
                      <div
                        style={{
                          fontSize: 13,
                          color: entry.install_state === "removed" ? "var(--a-check)" : "var(--a-ink)",
                          fontWeight: entry.install_state === "removed" ? 600 : 400,
                        }}
                      >
                        {t("update.install_state", { state: t(`install_state.${entry.install_state}`) })}
                      </div>
                    )}
                    {entry.next_action && (
                      <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        {t("common.next_action", {
                          action: messageText(entry.next_action_i18n, entry.next_action),
                        })}
                      </div>
                    )}
                    {entry.reinstall_command && (
                      <code
                        className="block break-all select-all"
                        style={{ fontFamily: "Consolas, monospace", fontSize: 12 }}
                      >
                        {entry.reinstall_command}
                      </code>
                    )}
                  </div>

                  {canRollbackThis && entry.backup_id && (
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void onRollback(entry.app_id, entry.backup_id!)}
                      className="inline-flex h-8 shrink-0 cursor-pointer items-center gap-1 rounded-md px-2.5 disabled:opacity-50"
                      style={{
                        fontSize: 12,
                        backgroundColor: "var(--a-surface-subtle)",
                        border: "1px solid var(--a-border-strong)",
                        color: "var(--a-ink)",
                      }}
                    >
                      <RotateCcw aria-hidden="true" size={12} />
                      <span>{t("common.roll_back")}</span>
                    </button>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </div>

      <div
        className="flex shrink-0 justify-end px-5 py-3"
        style={{
          backgroundColor: "var(--a-surface-subtle)",
          borderTop: "1px solid var(--a-border)",
        }}
      >
        <button
          type="button"
          onClick={onClose}
          className="h-8 cursor-pointer rounded-md px-3.5"
          style={{
            fontSize: 13,
            backgroundColor: "var(--a-surface)",
            border: "1px solid var(--a-border)",
            color: "var(--a-ink)",
          }}
        >
          {t("common.close")}
        </button>
      </div>
    </dialog>
  );
}
