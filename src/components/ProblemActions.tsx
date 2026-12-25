/**
 * @file ProblemActions.tsx
 * @brief 실패한 결과에서 문제 정보 복사 · 진단 파일 · GitHub 제보로 이어지는 단추
 */
import { useState } from "react";
import { getProblemText, openReportPage } from "../api.ts";
import { errorText, t } from "../i18n.ts";

const BUTTON = "h-7 cursor-pointer rounded-md px-2.5";
const STYLE = {
  fontSize: 12,
  backgroundColor: "var(--a-surface)",
  border: "1px solid var(--a-border-strong)",
  color: "var(--a-ink)",
};

export function ProblemActions({
  appId,
  code,
  reportsOpen,
  onDiagnose,
}: {
  appId: string;
  code?: string;
  reportsOpen: boolean;
  onDiagnose: (appId: string) => void;
}) {
  const [status, setStatus] = useState("");
  const copy = async () => {
    setStatus("");
    try {
      await navigator.clipboard.writeText(await getProblemText(appId));
      setStatus(t("problem.copied"));
    } catch {
      setStatus(t("problem.copy_failed"));
    }
  };
  return (
    <div data-testid="problem-actions" className="flex flex-wrap items-center gap-2">
      <button type="button" onClick={() => void copy()} className={BUTTON} style={STYLE}>
        {t("problem.copy")}
      </button>
      <button type="button" onClick={() => onDiagnose(appId)} className={BUTTON} style={STYLE}>
        {t("diagnostics.title")}
      </button>
      {reportsOpen && (
        <button
          type="button"
          onClick={() => openReportPage(code).catch((err) => setStatus(errorText(err)))}
          className={BUTTON}
          style={STYLE}
        >
          {t("problem.report")}
        </button>
      )}
      <span role="status" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
        {status}
      </span>
    </div>
  );
}
