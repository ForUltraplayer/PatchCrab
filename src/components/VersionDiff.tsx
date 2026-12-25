/**
 * @file VersionDiff.tsx
 * @brief 숫자 폭 고정(tabular-nums) 무잘림 버전 비교 · 긴 버전 두 줄 표시 · 무채색 미추적 표시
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
  const isUntracked = status === "untracked";

  const highlightColor = isOutdated
    ? "var(--a-accent)"
    : isRecent
      ? "var(--a-recent)"
      : isCheck
        ? "var(--a-check)"
        : "var(--a-ink-muted)";

  if (isUntracked) {
    return (
      <span
        className="tabular-nums shrink-0 text-right whitespace-nowrap"
        style={{
          fontSize: 13,
          color: "var(--a-ink-subtle)",
        }}
      >
        {installed}
      </span>
    );
  }

  if (!latest) {
    return (
      <span
        className="tabular-nums inline-flex shrink-0 flex-wrap items-center justify-end gap-x-1.5"
        style={{
          fontSize: 13,
          color: isCheck ? "var(--a-check)" : "var(--a-ink-subtle)",
        }}
      >
        <span className="whitespace-nowrap" style={{ color: "var(--a-ink-muted)" }}>
          {installed}
        </span>
        <span aria-hidden="true" style={{ opacity: 0.55 }}>
          ·
        </span>
        <span className="whitespace-nowrap">{isCheck ? "확인 필요" : "—"}</span>
      </span>
    );
  }

  const diff = splitChangePoint(installed, latest);
  const showEmphasis = (isOutdated || isRecent) && diff.changed.length > 0;
  const useTwoLines =
    installed.length > 11 || latest.length > 11 || installed.length + latest.length > 20;

  if (useTwoLines) {
    return (
      <span
        className="tabular-nums flex shrink-0 flex-col items-end leading-tight whitespace-nowrap"
        style={{ fontSize: 13 }}
      >
        <span style={{ color: "var(--a-ink-muted)" }}>{installed}</span>
        <span className="inline-flex items-center gap-1">
          <ArrowRight
            aria-hidden="true"
            size={12}
            strokeWidth={1.75}
            style={{ color: "var(--a-ink-subtle)", flexShrink: 0 }}
          />
          <span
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
      </span>
    );
  }

  return (
    <span
      className="tabular-nums grid shrink-0 items-center whitespace-nowrap"
      style={{
        gridTemplateColumns: "minmax(68px, auto) 14px minmax(76px, auto)",
        columnGap: 6,
        fontSize: 13,
      }}
    >
      <span className="text-right" style={{ color: "var(--a-ink-muted)" }}>
        {installed}
      </span>
      <ArrowRight
        aria-hidden="true"
        size={13}
        strokeWidth={1.75}
        style={{ color: "var(--a-ink-muted)", justifySelf: "center" }}
      />
      <span
        className="text-left"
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
