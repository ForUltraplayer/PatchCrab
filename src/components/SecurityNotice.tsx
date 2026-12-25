/**
 * @file SecurityNotice.tsx
 * @brief 상세 화면의 보안 안내(한 줄 안내와 이유, 접어 둔 근거)
 */
import { ShieldAlert } from "lucide-react";
import { openExternalUrl } from "../api.ts";
import {
  APPLICABILITY_LABEL,
  FIX_STATE_LABEL,
  NEEDS_CHECK_LABEL,
  SECURITY_SOURCE_LABEL,
  SEVERITY_LABEL,
  RISK_TIER_LABEL,
  describeSecurity,
  formatDateShort,
  formatSecurityLookup,
  formatTimeShort,
  getAppRisk,
  isConfirmedVulnerable,
  safeHttpsUrl,
} from "../format.ts";
import type { AppEntry, SecurityFinding } from "../types.ts";

function FindingRow({ finding }: { finding: SecurityFinding }) {
  const href = safeHttpsUrl(finding.url);
  const ids = [...new Set([finding.id, ...finding.cve_ids, ...finding.ghsa_ids])];
  const rows = [
    ["제목 (외부 원문)", finding.title?.content],
    ["취약한 버전 (외부 원문)", finding.vulnerable_range?.content],
    ["수정된 버전", finding.fixed_versions.join(", ")],
    ["업데이트", finding.applicability === "affected" ? FIX_STATE_LABEL[finding.fix_state] : null],
    ["확인이 필요한 이유", finding.needs_check_reason ? NEEDS_CHECK_LABEL[finding.needs_check_reason] : null],
    [
      "자료",
      [
        SECURITY_SOURCE_LABEL[finding.source],
        finding.checked_at
          ? `${formatDateShort(finding.checked_at)} ${formatTimeShort(finding.checked_at)} 확인`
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
          `심각도 ${SEVERITY_LABEL[finding.severity]}`,
          APPLICABILITY_LABEL[finding.applicability],
          finding.known_exploited ? "실제 공격에 쓰임 (CISA KEV)" : null,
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
          {finding.id} 원문 열기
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
  return (
    <section
      aria-label="보안 정보"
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
          업데이트 구분은 '{RISK_TIER_LABEL[risk.tier]}'입니다({risk.reason}). 자동으로 선택하지
          않으므로 직접 골라 업데이트하세요.
        </p>
      )}
      {(info.findings.length > 0 || info.lookups.length > 0) && (
        <details key={app.id} className="mt-2">
          <summary className="cursor-pointer" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
            {info.findings.length > 0 ? `근거 ${info.findings.length}건` : "조회한 자료"}
          </summary>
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
        </details>
      )}
    </section>
  );
}
