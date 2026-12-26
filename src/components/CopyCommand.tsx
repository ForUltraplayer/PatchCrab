/**
 * @file CopyCommand.tsx
 * @brief 터미널에 붙여 넣을 명령 표시와 복사
 */
import { useEffect, useRef, useState } from "react";
import { Check, Copy } from "lucide-react";
import { t } from "../i18n.ts";

type CopyState = "idle" | "copied" | "failed";

/** 명령을 단어 중간에서 끊으면 옵션을 잘못 읽게 되므로, 줄을 바꾸지 않고 옆으로 밀어 본다. */
export function CommandText({ command }: { command: string }) {
  return (
    <code tabIndex={0} className="ak-command">
      {command}
    </code>
  );
}

export function CopyCommand({ command }: { command: string }) {
  const [copyState, setCopyState] = useState<CopyState>("idle");
  const timerRef = useRef<number | undefined>(undefined);

  useEffect(() => () => window.clearTimeout(timerRef.current), []);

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
    <>
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <CommandText command={command} />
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
    </>
  );
}
