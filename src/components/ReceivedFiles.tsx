/**
 * @file ReceivedFiles.tsx
 * @brief 받은 파일 안내와 실제로 쓰는 프로그램에 딸린 Downloads 파일 목록
 */
import { FolderDown } from "lucide-react";
import { formatDisplayVersionForUi } from "../format.ts";
import { t } from "../i18n.ts";
import type { AppEntry } from "../types.ts";

const buttonStyle = {
  fontSize: 13,
  backgroundColor: "var(--a-surface)",
  border: "1px solid var(--a-border)",
  color: "var(--a-ink)",
};

export function ReceivedFiles({
  app,
  busy,
  onSetShown,
  onOpenProgram,
}: {
  app: AppEntry;
  busy: boolean;
  onSetShown: (shown: boolean) => void;
  onOpenProgram: (id: string) => void;
}) {
  const received = app.received_file;
  const copies = app.received_copies ?? [];
  if (received) {
    const programId = received.program_id;
    return (
      <div
        className="mt-4 rounded-md px-3.5 py-3"
        style={{
          backgroundColor: "var(--a-banner-bg)",
          border: "1px solid var(--a-banner-border)",
          fontSize: 13,
        }}
      >
        <p className="m-0 flex items-start gap-2">
          <FolderDown aria-hidden="true" size={15} className="mt-0.5 shrink-0" />
          <span>{t("received.notice", { reason: t(`received_reason.${received.reason}`) })}</span>
        </p>
        <div className="mt-2 flex flex-wrap gap-2">
          {programId && (
            <button
              type="button"
              onClick={() => onOpenProgram(programId)}
              className="ak-transition h-8 cursor-pointer rounded-md px-2.5"
              style={buttonStyle}
            >
              {t("received.open_program")}
            </button>
          )}
          <button
            type="button"
            disabled={busy}
            onClick={() => onSetShown(true)}
            className="ak-transition h-8 cursor-pointer rounded-md px-2.5 disabled:opacity-50"
            style={buttonStyle}
          >
            {t("received.show")}
          </button>
        </div>
      </div>
    );
  }
  return copies.length > 0 ? (
    <section aria-label={t("received.copies")} className="mt-5" style={{ fontSize: 13 }}>
      <h3 className="m-0 mb-1.5 font-semibold" style={{ fontSize: 13 }}>
        {t("received.copies")}
      </h3>
      <ul
        className="m-0 list-none rounded-md p-0"
        style={{ border: "1px solid var(--a-border)", backgroundColor: "var(--a-surface)" }}
      >
        {copies.map((copy, i) => (
          <li
            key={copy.id}
            className="px-3.5 py-2"
            style={{ borderTop: i > 0 ? "1px solid var(--a-border)" : undefined }}
          >
            <div className="flex flex-wrap items-baseline justify-between gap-x-3">
              <span className="min-w-0 font-medium break-all">{copy.file_name}</span>
              <span className="tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
                {formatDisplayVersionForUi(copy.version)}
              </span>
            </div>
            <div className="break-all" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
              {copy.path}
            </div>
          </li>
        ))}
      </ul>
    </section>
  ) : null;
}
