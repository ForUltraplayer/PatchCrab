/**
 * @file SecurityNotice.tsx
 * @brief 상세 화면의 보안 안내(한 줄 안내와 이유, 접어 둔 근거)
 */
import { ShieldAlert } from "lucide-react";
import { openExternalUrl } from "../api.ts";
import {
  describeSecurity,
  formatDateTime,
  formatSecurityLookup,
  getAppRisk,
  isConfirmedVulnerable,
  riskReasonText,
  riskTierLabel,
  safeHttpsUrl,
} from "../format.ts";
import { t } from "../i18n.ts";
import type { AppEntry, SecurityFinding } from "../types.ts";

function FindingRow({ finding }: { finding: SecurityFinding }) {
  const href = safeHttpsUrl(finding.url);
  const ids = [...new Set([finding.id, ...finding.cve_ids, ...finding.ghsa_ids])];
  const rows = [
    [t("security.finding_title"), finding.title?.content],
    [t("security.finding_range"), finding.vulnerable_range?.content],
    [t("security.finding_fixed"), finding.fixed_versions.join(", ")],
    [t("security.finding_update"), finding.applicability === "affected" ? t(`fix_state.${finding.fix_state}`) : null],
    [t("security.finding_reason"), finding.needs_check_reason ? t(`needs_check.${finding.needs_check_reason}`) : null],
    [
      t("security.finding_source"),
      [
        t(`security_source.${finding.source}`),
        finding.checked_at
          ? t("security.checked_at", { time: formatDateTime(finding.checked_at) })
          : null,
      ]
        .filter(Boolean)
        .join(" · "),
    ],
  ].filter((row): row is [string, string] => Boolean(row[1]));
  return (
    <li className="py-2.5" style={{ borderTop: "1px solid var(--a-border)" }}>
      <div className="font-medium break-all">{ids.join(" · ")}</div>
      <div style={{ color: "var(--a-ink-muted)" }}>
        {[
          t("security.severity", { severity: t(`severity.${finding.severity}`) }),
          t(`applicability.${finding.applicability}`),
          finding.known_exploited ? t("security.known_exploited") : null,
        ]
          .filter(Boolean)
          .join(" · ")}
      </div>
      <dl className="m-0 mt-1 space-y-0.5" style={{ fontSize: 12 }}>
        {rows.map(([label, value]) => (
          <div key={label}>
            <dt className="inline" style={{ color: "var(--a-ink-subtle)" }}>
              {label}:{" "}
            </dt>
            <dd className="m-0 inline break-words" style={{ color: "var(--a-ink-muted)" }}>
              {value}
            </dd>
          </div>
        ))}
      </dl>
      {href && (
        <a
          href={href}
          onClick={(e) => {
            e.preventDefault();
            void openExternalUrl(href);
          }}
          className="mt-1 inline-block underline underline-offset-2"
          style={{ fontSize: 12, color: "var(--a-ink)" }}
        >
          {t("security.open_original", { id: finding.id })}
        </a>
      )}
    </li>
  );
}

export function SecurityNotice({ app }: { app: AppEntry }) {
  const info = app.security;
  if (!info) return null;
  const { title, reasons } = describeSecurity(app);
  const confirmed = isConfirmedVulnerable(info);
  const risk = getAppRisk(app);
  const evidence = (info.findings.length > 0 || info.lookups.length > 0) && (
    <>
      <ul className="m-0 mt-2 list-none p-0">
        {info.findings.map((f) => (
          <FindingRow key={`${f.source}-${f.id}`} finding={f} />
        ))}
      </ul>
      <ul
        className="m-0 list-none space-y-0.5 p-0 pt-2"
        style={{ borderTop: "1px solid var(--a-border)", fontSize: 12, color: "var(--a-ink-subtle)" }}
      >
        {info.lookups.map((l) => (
          <li key={l.source}>{formatSecurityLookup(l)}</li>
        ))}
      </ul>
    </>
  );
  // 알려 줄 것이 없는 두 경우는 다른 경고를 가리지 않게 흐린 한 줄로 둔다. 조회 기록은 그 줄을 눌러 본다.
  const reason = info.no_information_reason ?? "not_covered";
  if (info.level === "no_information" && (reason === "not_covered" || reason === "no_data")) {
    return (
      <section aria-label={t("security.section")} className="mt-4" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
        {evidence ? (
          <details key={app.id}>
            <summary className="cursor-pointer">{reasons[0]}</summary>
            {evidence}
          </details>
        ) : (
          <p className="m-0">{reasons[0]}</p>
        )}
      </section>
    );
  }
  return (
    <section
      aria-label={t("security.section")}
      className="mt-4 rounded-md px-3.5 py-3"
      style={{
        backgroundColor: confirmed ? "var(--a-error-bg)" : "var(--a-surface)",
        border: `1px solid ${confirmed ? "var(--a-error-border)" : "var(--a-border)"}`,
        fontSize: 13,
      }}
    >
      <h3 className="m-0 flex items-start gap-1.5 font-semibold" style={{ fontSize: 13 }}>
        {confirmed && (
          <ShieldAlert
            aria-hidden="true"
            size={15}
            className="mt-0.5 shrink-0"
            style={{ color: "var(--a-check)" }}
          />
        )}
        <span>{title}</span>
      </h3>
      {reasons.map((line) => (
        <p key={line} className="m-0 mt-1" style={{ color: "var(--a-ink-muted)" }}>
          {line}
        </p>
      ))}
      {info.fixed_by_update && risk.tier === "when_needed" && (
        <p className="m-0 mt-1" style={{ color: "var(--a-ink-muted)" }}>
          {t("security.high_impact", {
            tier: riskTierLabel(risk.tier, risk.unclassified),
            reason: riskReasonText(risk),
          })}
        </p>
      )}
      {evidence && (
        <details key={app.id} className="mt-2">
          <summary className="cursor-pointer" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
            {info.findings.length > 0 ? t("security.evidence_count", { count: info.findings.length }) : t("security.lookups")}
          </summary>
          {evidence}
        </details>
      )}
    </section>
  );
}
