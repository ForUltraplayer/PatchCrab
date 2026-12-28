/**
 * @file VersionDiff.tsx
 * @brief 숫자 폭 고정(tabular-nums) 무잘림 버전 비교 · 긴 버전 두 줄 표시 · 무채색 미추적 표시
 */
import { ArrowRight } from "lucide-react";
import type { AppStatus } from "../types.ts";
import { formatVersionForUi } from "../format.ts";
import { sameVersion } from "../version.ts";
import { t } from "../i18n.ts";

interface VersionDiffProps {
  installedRaw: string | null;
  installedDisplay: string | null;
  latestRaw: string | null;
  latestDisplay: string | null;
  status: AppStatus;
  /** 설치 정보는 이전 버전이지만 실행 파일로 최신임을 확인했을 때의 파일 버전 */
  fileVersion?: string | null;
  /** 앱에서 업데이트할 수 없는 항목. 새 버전을 눈에 띄게 하면 바로 할 수 있는 것처럼 보인다. */
  manual?: boolean;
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
  fileVersion,
  manual = false,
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

  // 이미 최신이므로 화살표로 이으면 업데이트가 있는 것처럼 보인다.
  if (fileVersion) {
    return (
      <span className="tabular-nums flex w-full flex-col items-end leading-tight" style={{ fontSize: 13 }}>
        <span className="break-all text-right" style={{ color: "var(--a-ink-muted)" }}>
          {fileVersion}
        </span>
        <span className="text-right" style={{ fontSize: 11, color: "var(--a-ink-subtle)" }}>
          {t("version.from_file")}
        </span>
      </span>
    );
  }

  // 최신 버전이 설치된 버전과 같으면 한 번만 적는다.
  if (isUntracked || (latest && sameVersion(latest, installed))) {
    return (
      <span
        className={`tabular-nums w-full text-right ${installed.length > 22 ? "break-all leading-tight" : "whitespace-nowrap"}`}
        style={{
          fontSize: 13,
          color: isUntracked ? "var(--a-ink-subtle)" : "var(--a-ink-muted)",
        }}
      >
        {installed}
      </span>
    );
  }

  if (!latest) {
    return (
      <span
        className="tabular-nums inline-flex w-full flex-wrap items-center justify-end gap-x-1.5"
        style={{
          fontSize: 13,
          color: isCheck ? "var(--a-check)" : "var(--a-ink-subtle)",
        }}
      >
        <span
          className={installed.length > 22 ? "break-all text-right leading-tight" : "whitespace-nowrap"}
          style={{ color: "var(--a-ink-muted)" }}
        >
          {installed}
        </span>
        <span aria-hidden="true" style={{ opacity: 0.55 }}>
          ·
        </span>
        <span className="whitespace-nowrap">{isCheck ? t("status.needs_check") : "—"}</span>
      </span>
    );
  }

  const diff = splitChangePoint(installed, latest);
  const showEmphasis = !manual && (isOutdated || isRecent) && diff.changed.length > 0;
  const useTwoLines =
    installed.length > 10 || latest.length > 10 || installed.length + latest.length > 17;

  if (useTwoLines) {
    return (
      <span
        className="tabular-nums flex w-full flex-col items-end leading-tight"
        style={{ fontSize: 13 }}
      >
        <span
          className={installed.length > 22 ? "break-all text-right" : "whitespace-nowrap"}
          style={{ color: "var(--a-ink-muted)" }}
        >
          {installed}
        </span>
        <span className="inline-flex max-w-full items-center justify-end gap-1">
          <ArrowRight
            aria-hidden="true"
            size={12}
            strokeWidth={1.75}
            style={{ color: "var(--a-ink-subtle)", flexShrink: 0 }}
          />
          <span
            className={latest.length > 22 ? "break-all text-right" : "whitespace-nowrap"}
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
      className="tabular-nums inline-flex w-full items-center justify-end gap-1 whitespace-nowrap"
      style={{ fontSize: 13 }}
    >
      <span style={{ color: "var(--a-ink-muted)" }}>{installed}</span>
      <ArrowRight
        aria-hidden="true"
        size={13}
        strokeWidth={1.75}
        style={{ color: "var(--a-ink-muted)", flexShrink: 0 }}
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
  );
}
