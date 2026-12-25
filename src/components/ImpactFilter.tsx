/**
 * @file ImpactFilter.tsx
 * @brief 업데이트 영향별 필터 단추(작음 · 보통 · 큼 · 모름)
 */
import { riskTierColors } from "../format.ts";
import { t } from "../i18n.ts";
import { IMPACTS, type Impact } from "../selection.ts";
import type { UpdateRiskTier } from "../types.ts";
import { RiskGlyph } from "./DetailPane.tsx";

/** 목록의 표시와 같은 색과 아이콘을 쓴다. 영향 모름은 영향 보통과 같은 모양이다. */
const TIER: Record<Impact, UpdateRiskTier> = {
  low: "easy",
  medium: "one_by_one",
  high: "when_needed",
  unknown: "one_by_one",
};

export function impactLabel(impact: Impact): string {
  return impact === "low"
    ? t("core.risk_easy")
    : impact === "medium"
      ? t("core.risk_one_by_one")
      : impact === "high"
        ? t("core.risk_when_needed")
        : t("core.risk_unknown");
}

export function ImpactFilter({
  counts,
  active,
  onChange,
}: {
  counts: Record<Impact, number>;
  active: readonly Impact[];
  onChange: (next: Impact[]) => void;
}) {
  return (
    <div role="group" aria-label={t("impact.group")} className="ak-impact-filter">
      <span aria-hidden="true" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
        {t("impact.heading")}
      </span>
      {IMPACTS.map((impact) => {
        const on = active.includes(impact);
        const colors = riskTierColors(TIER[impact]);
        return (
          <button
            key={impact}
            type="button"
            aria-pressed={on}
            aria-label={t("impact.toggle", { impact: impactLabel(impact), count: counts[impact] })}
            data-impact={impact}
            onClick={() => onChange(on ? active.filter((i) => i !== impact) : [...active, impact])}
            className="ak-transition inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded-md px-1.5 whitespace-nowrap"
            style={{
              fontSize: 12,
              fontWeight: on ? 600 : 400,
              border: `1px solid ${on ? colors.fg : "var(--a-border)"}`,
              boxShadow: on ? `inset 0 0 0 1px ${colors.fg}` : undefined,
              backgroundColor: on ? colors.bg : "transparent",
              color: on ? colors.fg : "var(--a-ink-muted)",
            }}
          >
            <span className="inline-flex" style={{ color: colors.fg }}>
              <RiskGlyph tier={TIER[impact]} size={11} />
            </span>
            <span>{t(`impact.${impact}`)}</span>
            <span className="tabular-nums">{counts[impact]}</span>
          </button>
        );
      })}
    </div>
  );
}
