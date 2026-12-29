/**
 * @file WingetLink.tsx
 * @brief winget 연결 끊기 · 다시 쓰기와, 스스로 연결하지 못한 프로그램의 후보 ID 찾기 · 확정
 */
import { useEffect, useState } from "react";
import { AlertTriangle, Search } from "lucide-react";
import { findWingetCandidates } from "../api.ts";
import { errorText, t } from "../i18n.ts";
import { wingetActions } from "../selection.ts";
import type { AppEntry, WingetCandidate, WingetCandidateReport } from "../types.ts";

/** 제거 목록에 등록되어 있으나 winget이 스스로 연결하지 않은 프로그램만 ID를 확정할 수 있다. */
export function canLinkWinget(app: AppEntry): boolean {
  return (
    app.sources.includes("registry") &&
    Boolean(app.registry_arp_id) &&
    (!app.winget?.package_id || Boolean(app.winget.confirmed_match))
  );
}

function CandidateItem({
  candidate,
  busy,
  onConfirm,
}: {
  candidate: WingetCandidate;
  busy: boolean;
  onConfirm: (packageId: string) => void;
}) {
  const warnings = [
    candidate.other_edition && t("winget_link.other_edition"),
    candidate.catalog_older && t("winget_link.catalog_older"),
  ].filter((text): text is string => Boolean(text));
  return (
    <li className="px-3 py-2.5" style={{ borderTop: "1px solid var(--a-border)" }}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 flex-1">
          <div className="font-medium break-all">{candidate.package_id}</div>
          <div className="break-words" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
            {[
              candidate.name,
              candidate.catalog_version && t("winget.catalog", { version: candidate.catalog_version }),
              t(`winget_match.${candidate.match}`),
            ]
              .filter(Boolean)
              .join(" · ")}
          </div>
        </div>
        {candidate.match === "matched" && (
          <button
            type="button"
            disabled={busy}
            aria-label={t("winget.confirm_label", { id: candidate.package_id })}
            onClick={() => onConfirm(candidate.package_id)}
            className="ak-transition h-8 shrink-0 cursor-pointer rounded-md px-2.5 font-medium disabled:opacity-50"
            style={{
              fontSize: 13,
              border: 0,
              backgroundColor: "var(--a-accent-soft)",
              color: "var(--a-accent)",
            }}
          >
            {t("winget.confirm")}
          </button>
        )}
      </div>
      {candidate.available_version && (
        <p className="m-0 mt-1" style={{ fontSize: 12 }}>
          {t("winget_link.available", { version: candidate.available_version })}
        </p>
      )}
      {warnings.map((text) => (
        <p
          key={text}
          className="m-0 mt-1 flex items-start gap-1.5"
          style={{ fontSize: 12, color: "var(--a-recent)" }}
        >
          <AlertTriangle aria-hidden="true" size={13} className="mt-0.5 shrink-0" />
          <span>{text}</span>
        </p>
      ))}
    </li>
  );
}

export function WingetLink({
  app,
  busy,
  autoFind = false,
  onSetWingetId,
}: {
  app: AppEntry;
  busy: boolean;
  /** 화면 검증에서 후보를 바로 표시한다. */
  autoFind?: boolean;
  onSetWingetId: (packageId: string | null) => void;
}) {
  const [report, setReport] = useState<WingetCandidateReport | null>(null);
  const [finding, setFinding] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const find = async () => {
    setFinding(true);
    setError(null);
    try {
      setReport(await findWingetCandidates(app.id));
    } catch (err) {
      setError(errorText(err));
    } finally {
      setFinding(false);
    }
  };

  useEffect(() => {
    if (autoFind) void find();
    // 처음 한 번만 찾는다.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const { linked, restore } = wingetActions(app);
  const others = report?.candidates.filter((c) => c.match === "not_matched") ?? [];
  const listed = report?.candidates.filter((c) => c.match !== "not_matched") ?? [];
  const action = {
    type: "button",
    disabled: busy || finding,
    className: "ak-transition inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-md px-2.5 disabled:opacity-50",
    style: { fontSize: 13, backgroundColor: "var(--a-surface)", border: "1px solid var(--a-border)", color: "var(--a-ink)" },
  } as const;
  return (
    <section
      aria-label={t("winget.title")}
      className="mt-5 rounded-md"
      style={{ border: "1px solid var(--a-border)", backgroundColor: "var(--a-surface)", fontSize: 13 }}
    >
      <div className="px-3.5 py-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="m-0 font-semibold" style={{ fontSize: 13 }}>
            {t("winget.title")}
          </h3>
          {/* 연결을 끊은 뒤에도 후보를 찾을 수 있어야, 잘못 이어졌던 ID 대신 맞는 ID를 고를 수 있다. */}
          <div className="flex flex-wrap items-center gap-2">
            {(linked || restore) && (
              <button {...action} data-testid="winget-pin" onClick={() => onSetWingetId(linked ? null : restore)}>
                {linked ? t("winget.unlink") : t("winget.restore")}
              </button>
            )}
            {!linked && (
              <button {...action} data-testid="winget-find" onClick={() => void find()}>
                <Search aria-hidden="true" size={13} />
                <span>{finding ? t("winget.finding") : t("winget.find")}</span>
              </button>
            )}
          </div>
        </div>
        {linked ? (
          <>
            <p className="m-0 mt-1 break-words">
              {app.winget?.confirmed_match ? `${t("winget.confirmed")}: ` : ""}
              {/* 가운뎃점을 ID와 한 덩어리로 두어야 줄 맨 앞에 남지 않는다. */}
              <span className="inline-block break-all">
                <strong>{linked}</strong>
                {app.winget?.confirmed_match && "\u00a0·"}
              </span>
              {app.winget?.confirmed_match && ` ${t(`winget_match.${app.winget.confirmed_match}`)}`}
            </p>
            <p className="m-0 mt-1" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
              {t("winget.unlink_hint")}
            </p>
          </>
        ) : restore ? (
          <p className="m-0 mt-1 break-words">
            {t(app.other_winget ? "winget.not_used" : "winget.unlinked")} <strong className="inline-block break-all">{restore}</strong>
          </p>
        ) : (
          <p className="m-0 mt-1" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
            {t("winget.hint")}
          </p>
        )}
        {error && (
          <p role="alert" className="m-0 mt-1.5 break-words" style={{ color: "var(--a-check)" }}>
            {error}
          </p>
        )}
        {report && !linked && listed.length === 0 && (
          <p role="status" className="m-0 mt-1.5">
            {t("winget.none")}
          </p>
        )}
      </div>
      {report && !linked && (
        <>
          <ul className="m-0 list-none p-0">
            {listed.map((candidate) => (
              <CandidateItem
                key={candidate.package_id}
                candidate={candidate}
                busy={busy}
                onConfirm={onSetWingetId}
              />
            ))}
          </ul>
          {others.length > 0 && (
            <details style={{ borderTop: "1px solid var(--a-border)" }}>
              <summary className="cursor-pointer px-3 py-2" style={{ fontSize: 12, color: "var(--a-ink-muted)" }}>
                {t("winget.others", { count: others.length })}
              </summary>
              <ul className="m-0 list-none p-0">
                {others.map((candidate) => (
                  <CandidateItem
                    key={candidate.package_id}
                    candidate={{ ...candidate, available_version: null, catalog_older: false, other_edition: false }}
                    busy={busy}
                    onConfirm={onSetWingetId}
                  />
                ))}
              </ul>
            </details>
          )}
          {report.unchecked > 0 && (
            <p
              className="m-0 px-3 py-2"
              style={{ borderTop: "1px solid var(--a-border)", fontSize: 12, color: "var(--a-ink-muted)" }}
            >
              {t("winget_link.unchecked", { count: report.unchecked })}
            </p>
          )}
        </>
      )}
    </section>
  );
}
