/**
 * @file HistoryDialog.tsx
 * @brief 업데이트·되돌리기 기록 조회 및 무설치 백업 복원 대화상자
 */
import { useEffect, useRef } from "react";
import { RotateCcw } from "lucide-react";
import { formatDateShort, formatDisplayVersionForUi, formatTimeShort } from "../format.ts";
import type { BackupRecord, HistoryOutcome, HistoryRecord } from "../types.ts";

interface HistoryDialogProps {
  open: boolean;
  entries: HistoryRecord[];
  backupsByApp: Record<string, BackupRecord[]>;
  busy: boolean;
  onClose: () => void;
  onRollback: (appId: string, backupId: string) => Promise<void>;
}

function outcomeText(o: HistoryOutcome): { label: string; color: string } {
  switch (o) {
    case "succeeded":
      return { label: "완료", color: "var(--a-accent)" };
    case "reboot_required":
      return { label: "재부팅 필요", color: "var(--a-recent)" };
    case "user_cancelled":
      return { label: "취소됨", color: "var(--a-ink-muted)" };
    case "needs_verification":
      return { label: "확인 불가", color: "var(--a-recent)" };
    case "rolled_back":
      return { label: "되돌림", color: "var(--a-ink-muted)" };
    case "failed":
      return { label: "실패", color: "var(--a-check)" };
  }
}

export function HistoryDialog({
  open,
  entries,
  backupsByApp,
  busy,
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
          업데이트 기록 · 되돌리기
        </h1>
        <p className="m-0 mt-1" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
          무설치 프로그램은 보관된 백업으로 되돌릴 수 있습니다. 설치형과 winget은 되돌리기를 보장하지 않습니다.
        </p>
      </div>

      <div className="app-scroll min-h-0 flex-1 overflow-y-auto px-5 py-3">
        {entries.length === 0 ? (
          <div
            className="flex h-36 items-center justify-center"
            style={{ fontSize: 14, color: "var(--a-ink-muted)" }}
          >
            아직 업데이트 기록이 없습니다.
          </div>
        ) : (
          <ul className="m-0 list-none p-0">
            {entries.map((entry) => {
              const meta = outcomeText(entry.outcome);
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
                        {formatDateShort(entry.timestamp)} {formatTimeShort(entry.timestamp)}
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
                      {entry.message}
                    </div>
                    {entry.next_action && (
                      <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                        다음 조치: {entry.next_action}
                      </div>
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
                      <span>되돌리기</span>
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
          닫기
        </button>
      </div>
    </dialog>
  );
}
