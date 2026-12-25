/**
 * @file PackageCommand.tsx
 * @brief npm · uv 도구의 업데이트 명령 표시와 복사(앱에서는 실행하지 않음)
 */
import { useEffect, useRef, useState } from "react";
import { Check, Copy } from "lucide-react";
import { t } from "../i18n.ts";
import type { PackageInfo } from "../types.ts";

type CopyState = "idle" | "copied" | "failed";

export function PackageCommand({ pkg }: { pkg: PackageInfo }) {
  const [copyState, setCopyState] = useState<CopyState>("idle");
  const timerRef = useRef<number | undefined>(undefined);

  useEffect(() => () => window.clearTimeout(timerRef.current), []);

  const command = pkg.update_command;
  if (!command) {
    return pkg.command_unavailable ? (
      <p className="m-0 mt-4" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
        {t(`command.unavailable.${pkg.command_unavailable}`)}
      </p>
    ) : null;
  }

  const handleCopy = async () => {
    window.clearTimeout(timerRef.current);
    setCopyState("idle");
    try {
      await navigator.clipboard.writeText(command);
      setCopyState("copied");
    } catch {
      setCopyState("failed");
    }
    timerRef.current = window.setTimeout(() => setCopyState("idle"), 4000);
  };

  return (
    <section
      aria-label={t("command.title")}
      className="mt-4 rounded-md px-3.5 py-3"
      style={{
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border)",
        fontSize: 13,
      }}
    >
      <h3 className="m-0 font-semibold" style={{ fontSize: 13 }}>
        {t("command.title")}
      </h3>
      <p className="m-0 mt-1" style={{ color: "var(--a-ink-muted)" }}>
        {t("command.hint")}
      </p>
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <code
          className="min-w-0 flex-1 rounded px-2.5 py-1.5 break-all select-all"
          style={{
            fontFamily: "Consolas, monospace",
            backgroundColor: "var(--a-surface-subtle)",
            border: "1px solid var(--a-border)",
          }}
        >
          {command}
        </code>
        <button
          type="button"
          onClick={() => void handleCopy()}
          className="ak-transition inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md px-3 font-medium"
          style={{
            fontSize: 13,
            backgroundColor: "var(--a-accent-soft)",
            border: 0,
            color: "var(--a-accent)",
          }}
        >
          {copyState === "copied" ? (
            <Check aria-hidden="true" size={14} />
          ) : (
            <Copy aria-hidden="true" size={14} />
          )}
          <span>{t("command.copy")}</span>
        </button>
      </div>
      <span role="status" className="mt-1 block" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
        {copyState === "copied" && t("command.copied")}
        {copyState === "failed" && t("command.copy_failed")}
      </span>
    </section>
  );
}
