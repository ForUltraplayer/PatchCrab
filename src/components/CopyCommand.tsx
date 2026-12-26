/**
 * @file CopyCommand.tsx
 * @brief 터미널에 붙여 넣을 명령 표시와 복사
 */
import { Fragment, useEffect, useRef, useState } from "react";
import { Check, Copy } from "lucide-react";
import { t } from "../i18n.ts";
import { ActionButton } from "./DialogParts.tsx";

type CopyState = "idle" | "copied" | "failed";

/**
 * 끝이 잘리지 않게 줄을 바꾼다. 화면에서만 바뀌고 복사하면 원래의 한 줄이다.
 * 낱말마다 상자로 나눠 `--scope` 같은 옵션이 붙임표에서 갈라지지 않게 한다. 한 줄보다 긴 낱말만 안에서 끊는다.
 */
export function CommandText({ command }: { command: string }) {
  return (
    <code className="ak-command">
      {command.split(" ").map((word, i) => (
        <Fragment key={i}>
          {i > 0 && " "}
          <span>{word}</span>
        </Fragment>
      ))}
    </code>
  );
}

function useCopy(value: string) {
  const [state, setState] = useState<CopyState>("idle");
  const timerRef = useRef<number | undefined>(undefined);

  useEffect(() => () => window.clearTimeout(timerRef.current), []);

  const copy = async () => {
    window.clearTimeout(timerRef.current);
    setState("idle");
    try {
      await navigator.clipboard.writeText(value);
      setState("copied");
    } catch {
      setState("failed");
    }
    timerRef.current = window.setTimeout(() => setState("idle"), 4000);
  };
  return { state, copy };
}

function CopyStatus({ state }: { state: CopyState }) {
  return (
    <span role="status" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
      {state === "copied" && t("command.copied")}
      {state === "failed" && t("command.copy_failed")}
    </span>
  );
}

/** 긴 값은 앞부분만 보여 주고 전체를 복사한다. */
export function CopyValue({ value, shown }: { value: string; shown: string }) {
  const { state, copy } = useCopy(value);
  return (
    <span className="inline-flex flex-wrap items-center gap-2">
      <code title={value} style={{ fontFamily: "Consolas, monospace", fontSize: 12 }}>
        {shown}…
      </code>
      <ActionButton small onClick={() => void copy()}>
        <Copy aria-hidden="true" size={12} />
        <span>{t("common.copy")}</span>
      </ActionButton>
      <CopyStatus state={state} />
    </span>
  );
}

export function CopyCommand({ command }: { command: string }) {
  const { state, copy } = useCopy(command);

  return (
    <>
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <CommandText command={command} />
        <button
          type="button"
          onClick={() => void copy()}
          className="ak-transition inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md px-3 font-medium"
          style={{
            fontSize: 13,
            backgroundColor: "var(--a-accent-soft)",
            border: 0,
            color: "var(--a-accent)",
          }}
        >
          {state === "copied" ? (
            <Check aria-hidden="true" size={14} />
          ) : (
            <Copy aria-hidden="true" size={14} />
          )}
          <span>{t("command.copy")}</span>
        </button>
      </div>
      <span className="mt-1 block">
        <CopyStatus state={state} />
      </span>
    </>
  );
}
