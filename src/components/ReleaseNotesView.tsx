/**
 * @file ReleaseNotesView.tsx
 * @brief 제작자 릴리스 노트 원문 안전 렌더링(HTML·스크립트 미실행, https 링크만 열기)
 */
import type { ReactNode } from "react";
import { openExternalUrl } from "../api.ts";
import { safeHttpsUrl } from "../format.ts";
import { t } from "../i18n.ts";

interface ReleaseNotesViewProps {
  text: string | null | undefined;
}

function renderInlineLinks(line: string): ReactNode[] {
  const parts = line.split(/(https:\/\/[^\s)]+)/g);
  return parts.map((part, idx) => {
    const safe = safeHttpsUrl(part);
    if (safe) {
      return (
        <a
          key={idx}
          href={safe}
          onClick={(e) => {
            e.preventDefault();
            void openExternalUrl(safe);
          }}
          className="underline underline-offset-2 break-all"
          style={{ color: "var(--a-accent)" }}
        >
          {part}
        </a>
      );
    }
    return <span key={idx}>{part}</span>;
  });
}

export function ReleaseNotesView({ text }: ReleaseNotesViewProps) {
  if (!text || text.trim().length === 0) {
    return (
      <p className="m-0" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
        {t("notes.none")}
      </p>
    );
  }

  const lines = text.split(/\r?\n/);
  return (
    <div className="space-y-1.5" style={{ fontSize: 13, lineHeight: 1.55, color: "var(--a-ink)" }}>
      {lines.map((raw, idx) => {
        const line = raw.trim();
        if (!line) {
          return <div key={idx} className="h-1" />;
        }
        if (line.startsWith("### ") || line.startsWith("## ") || line.startsWith("# ")) {
          const title = line.replace(/^#{1,3}\s+/, "");
          return (
            <h4
              key={idx}
              style={{
                fontSize: 13,
                fontWeight: 600,
                color: "var(--a-ink)",
                margin: "8px 0 2px",
              }}
            >
              {title}
            </h4>
          );
        }
        if (line.startsWith("- ") || line.startsWith("* ")) {
          return (
            <div key={idx} className="flex gap-2 pl-1">
              <span aria-hidden="true" style={{ color: "var(--a-ink-muted)" }}>
                •
              </span>
              <span className="min-w-0 break-words">{renderInlineLinks(line.slice(2))}</span>
            </div>
          );
        }
        return (
          <p key={idx} className="m-0 break-words">
            {renderInlineLinks(line)}
          </p>
        );
      })}
    </div>
  );
}
