/**
 * @file VersionDiff.tsx
 * @brief 숫자 폭 고정(tabular-nums) 버전 비교 · 고정 열 정렬 · 변경 세그먼트부터 강조 표시
 */
import { ArrowRight } from "lucide-react";
import type { AppStatus } from "../types.ts";
import { formatVersionForUi } from "../format.ts";

interface VersionDiffProps {
  installedRaw: string | null;
  installedDisplay: string | null;
  latestRaw: string | null;
  latestDisplay: string | null;
  status: AppStatus;
}

function splitChangePoint(from: string, to: string): { same: string; changed: string } {
  const a = from.split(".");
  const b = to.split(".");
  let idx = 0;
  while (idx < b.length && idx < a.length && a[idx] === b[idx]) {
    idx += 1;
  }
  if (idx === 0) {
    return { same: "", changed: to };
  }
  if (idx >= b.length) {
    return { same: to, changed: "" };
  }
  return {
    same: `${b.slice(0, idx).join(".")}.`,
    changed: b.slice(idx).join("."),
  };
}

export function VersionDiff({
  installedRaw,
  installedDisplay,
  latestRaw,
  latestDisplay,
  status,
}: VersionDiffProps) {
  const installed = formatVersionForUi(installedRaw, installedDisplay);
  const hasLatest = Boolean((latestDisplay ?? latestRaw ?? "").trim());
  const latest = hasLatest ? formatVersionForUi(latestRaw, latestDisplay) : null;
  const isOutdated = status === "outdated";
  const isRecent = status === "recent";
  const isCheck = status === "needs_check";

  const highlightColor = isOutdated
    ? "var(--a-accent)"
    : isRecent
      ? "var(--a-recent)"
      : isCheck
        ? "var(--a-check)"
        : "var(--a-ink-muted)";

  if (!latest) {
    return (
      <span
        className="tabular-nums grid shrink-0 items-center whitespace-nowrap"
        style={{
          gridTemplateColumns: "82px 14px 100px",
          columnGap: 6,
          fontSize: 13,
          color: isCheck ? "var(--a-check)" : "var(--a-ink-muted)",
        }}
        title={`${installed} · 출처 미연결`}
      >
        <span className="truncate text-right" style={{ color: "var(--a-ink-muted)" }}>
          {installed}
        </span>
        <span aria-hidden="true" className="text-center" style={{ opacity: 0.55 }}>
          ·
        </span>
        <span className="truncate text-left">{isCheck ? "출처 미연결" : "확인 필요"}</span>
      </span>
    );
  }

  const diff = splitChangePoint(installed, latest);
  const showEmphasis = (isOutdated || isRecent) && diff.changed.length > 0;

  return (
    <span
      className="tabular-nums grid shrink-0 items-center whitespace-nowrap"
      style={{
        gridTemplateColumns: "82px 14px 100px",
        columnGap: 6,
        fontSize: 13,
      }}
      title={`${installed} → ${latest}`}
    >
      <span className="truncate text-right" style={{ color: "var(--a-ink-muted)" }}>
        {installed}
      </span>
      <ArrowRight
        aria-hidden="true"
        size={13}
        strokeWidth={1.75}
        style={{ color: "var(--a-ink-muted)", justifySelf: "center" }}
      />
      <span
        className="truncate text-left"
        style={{
          fontWeight: showEmphasis ? 600 : 400,
          color: isCheck ? "var(--a-check)" : "var(--a-ink-muted)",
        }}
      >
        {showEmphasis ? (
          <>
            <span style={{ color: "var(--a-ink-muted)", fontWeight: 400 }}>{diff.same}</span>
            <span style={{ color: highlightColor }}>{diff.changed}</span>
          </>
        ) : (
          latest
        )}
      </span>
    </span>
  );
}
