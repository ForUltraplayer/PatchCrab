/**
 * @file BatchReviewDialog.tsx
 * @brief 유력 저장소 후보 일괄 비교·선택 연결 대화상자(기본값 모두 체크 해제)
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { ExternalLink, Star } from "lucide-react";
import { openExternalUrl } from "../api.ts";
import { formatDateShort, formatVersionForUi, safeHttpsUrl } from "../format.ts";
import { currentLanguage, messageText, t, tNodes } from "../i18n.ts";
import type { AppEntry, BatchLinkInput } from "../types.ts";
import { CloseButton, DialogError } from "./DialogParts.tsx";

interface BatchReviewDialogProps {
  open: boolean;
  apps: AppEntry[];
  remainingCount: number;
  busy: boolean;
  error: string | null;
  onDismissError: () => void;
  onClose: () => void;
  onConfirmLinks: (links: BatchLinkInput[]) => Promise<void>;
}

export function BatchReviewDialog({
  open,
  apps,
  remainingCount,
  busy,
  error,
  onDismissError,
  onClose,
  onConfirmLinks,
}: BatchReviewDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const [selectedRepos, setSelectedRepos] = useState<Record<string, string>>({});

  useEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    if (open) {
      // 기본값은 항상 모두 체크 해제한다.
      setSelectedRepos({});
      if (!dialog.open) {
        dialog.showModal();
        // 첫 포커스를 제목으로 두어 닫기 버튼에 초기 테두리가 뜨지 않고 Tab으로 첫 체크박스에 진입한다.
        titleRef.current?.focus();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open]);

  const rows = useMemo(
    () =>
      apps
        .map((app) => ({
          app,
          strong: app.candidates.filter((c) => c.strong_match),
        }))
        .filter((r) => r.strong.length > 0),
    [apps],
  );

  const selectedLinks = useMemo<BatchLinkInput[]>(
    () =>
      Object.entries(selectedRepos)
        .filter(([, repo]) => Boolean(repo))
        .map(([app_id, repo]) => ({ app_id, repo })),
    [selectedRepos],
  );

  const toggleSelection = (appId: string, repo: string) => {
    setSelectedRepos((prev) => {
      if (prev[appId] === repo) {
        const next = { ...prev };
        delete next[appId];
        return next;
      }
      return { ...prev, [appId]: repo };
    });
  };

  return (
    <dialog
      ref={ref}
      aria-labelledby="batch-review-title"
      onClose={onClose}
      className="m-auto w-[min(960px,95vw)] max-h-[86vh] flex-col rounded-lg p-0"
      style={{
        display: open ? "flex" : undefined,
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border-strong)",
        color: "var(--a-ink)",
      }}
    >
      <div
        className="shrink-0 px-5 py-4"
        style={{ borderBottom: "1px solid var(--a-border)" }}
      >
        <h1
          ref={titleRef}
          id="batch-review-title"
          tabIndex={-1}
          className="m-0 font-semibold"
          style={{ fontSize: 16, outline: "none" }}
        >
          {t("review.title")}
        </h1>
        <p className="m-0 mt-1" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
          {t("review.hint", { count: rows.length })}
        </p>
        {remainingCount > 0 && (
          <p
            className="m-0 mt-2 rounded-md px-3 py-1.5"
            style={{
              fontSize: 13,
              backgroundColor: "var(--a-banner-bg)",
              border: "1px solid var(--a-banner-border)",
              color: "var(--a-ink)",
            }}
          >
            {t("review.remaining", { count: remainingCount })}
          </p>
        )}
      </div>

      <DialogError error={error} onDismiss={onDismissError} testId="review-error" />

      <div className="app-scroll min-h-0 flex-auto overflow-y-auto">
        {rows.length === 0 ? (
          <div
            className="flex h-36 items-center justify-center p-6"
            style={{ fontSize: 14, color: "var(--a-ink-muted)" }}
          >
            {t("review.empty")}
          </div>
        ) : (
          <>
            <div
              className="ak-review-head sticky top-0 z-10 px-5 py-2 font-medium"
              style={{
                backgroundColor: "var(--a-surface-subtle)",
                borderBottom: "1px solid var(--a-border)",
                fontSize: 12,
                color: "var(--a-ink-subtle)",
              }}
            >
              <span aria-hidden="true" />
              <span>{t("review.app")}</span>
              <span>{t("review.publisher")}</span>
              <span>{t("review.repo")}</span>
              <span className="text-right">{t("review.stars")}</span>
              <span className="text-right">{t("review.latest_release")}</span>
            </div>
            <ul className="m-0 list-none p-0">
              {rows.map(({ app, strong }) =>
                strong.map((cand, cIdx) => {
                  const checked = selectedRepos[app.id] === cand.full_name;
                  const repoHref = safeHttpsUrl(cand.html_url);
                  const latestTag = cand.latest_release_tag ?? null;
                  const latestDate = cand.latest_release_date
                    ? formatDateShort(cand.latest_release_date)
                    : null;
                  const versionText = formatVersionForUi(
                    app.installed_version_raw,
                    app.installed_version_display,
                  );
                  const checkboxId = `review-${app.id}-${cIdx}`;

                  return (
                    <li
                      key={`${app.id}-${cand.full_name}`}
                      className="ak-review-row px-5 py-3"
                      style={{
                        borderBottom: "1px solid var(--a-border)",
                        backgroundColor: checked ? "var(--a-row-active)" : "transparent",
                      }}
                    >
                      <div className="flex items-start pt-0.5">
                        {/* 한 프로그램에는 저장소 하나만 연결하므로 후보가 여럿이면 하나를 고르는 단추로 둔다. */}
                        <input
                          id={checkboxId}
                          type={strong.length > 1 ? "radio" : "checkbox"}
                          name={`review-${app.id}`}
                          checked={checked}
                          aria-label={t("review.select_label", { name: app.name, repo: cand.full_name })}
                          onChange={() => toggleSelection(app.id, cand.full_name)}
                          // 고른 것을 한 번 더 누르면 해제할 수 있게 한다.
                          onClick={() => strong.length > 1 && checked && toggleSelection(app.id, cand.full_name)}
                          className="h-4 w-4 cursor-pointer"
                        />
                      </div>

                      <div className="min-w-0">
                        <label
                          htmlFor={checkboxId}
                          className="block cursor-pointer font-medium break-words"
                          style={{ fontSize: 13 }}
                        >
                          {app.name}
                          {app.disambiguator ? (
                            <span
                              className="ml-1.5 font-normal"
                              style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                            >
                              {messageText(app.disambiguator_i18n, app.disambiguator)}
                            </span>
                          ) : null}
                        </label>
                        <div
                          className="tabular-nums break-all"
                          style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}
                        >
                          {t("review.installed", { version: versionText })}
                        </div>
                      </div>

                      <div
                        className="min-w-0 break-words"
                        style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
                      >
                        <span className="ak-review-mobile-label">{t("review.publisher")}: </span>
                        {app.publisher || t("unknown")}
                      </div>

                      <div className="min-w-0 space-y-0.5">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span className="font-medium break-all" style={{ fontSize: 13 }}>
                            {cand.full_name}
                          </span>
                          {repoHref && (
                            <button
                              type="button"
                              onClick={() => void openExternalUrl(repoHref)}
                              className="inline-flex min-h-6 cursor-pointer items-center gap-1 rounded px-1.5"
                              style={{
                                fontSize: 12,
                                backgroundColor: "var(--a-surface-subtle)",
                                border: "1px solid var(--a-border)",
                                color: "var(--a-ink-muted)",
                              }}
                            >
                              <ExternalLink aria-hidden="true" size={11} />
                              <span>{t("review.open")}</span>
                            </button>
                          )}
                        </div>
                        <div style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
                          {messageText(cand.match_reason_i18n, cand.match_reason)}
                        </div>
                      </div>

                      <div
                        className="tabular-nums ak-review-num"
                        style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
                      >
                        <span className="ak-review-mobile-label">{t("review.stars")}: </span>
                        <span className="inline-flex items-center gap-1">
                          <Star aria-hidden="true" size={12} style={{ color: "var(--a-ink-subtle)" }} />
                          <span>{cand.stars.toLocaleString(currentLanguage())}</span>
                        </span>
                      </div>

                      <div
                        className="tabular-nums ak-review-num"
                        style={{ fontSize: 12, color: "var(--a-ink-muted)" }}
                      >
                        <span className="ak-review-mobile-label">{t("review.latest_release")}: </span>
                        {latestTag || latestDate ? (
                          <div className="inline-flex flex-col items-end ak-review-rel">
                            {latestTag && (
                              <span className="whitespace-nowrap" style={{ color: "var(--a-ink)" }}>
                                {latestTag}
                              </span>
                            )}
                            {latestDate && <span className="whitespace-nowrap">{latestDate}</span>}
                          </div>
                        ) : (
                          <span>{t("common.no_record")}</span>
                        )}
                      </div>
                    </li>
                  );
                }),
              )}
            </ul>
          </>
        )}
      </div>

      <div
        className="flex shrink-0 flex-wrap items-center justify-between gap-3 px-5 py-3"
        style={{
          backgroundColor: "var(--a-surface-subtle)",
          borderTop: "1px solid var(--a-border)",
        }}
      >
        <div className="flex items-center gap-3" style={{ fontSize: 13 }}>
          <span className="tabular-nums" style={{ color: "var(--a-ink-muted)" }}>
            {tNodes(
              "review.selected",
              { count: selectedLinks.length },
              {
                count: (
                  <strong key="count" style={{ color: "var(--a-ink)" }}>
                    {selectedLinks.length}
                  </strong>
                ),
              },
            )}
          </span>
          <button
            type="button"
            disabled={selectedLinks.length === 0 || busy}
            onClick={() => setSelectedRepos({})}
            className="cursor-pointer border-0 bg-transparent underline underline-offset-2 disabled:opacity-40"
            style={{ fontSize: 13, color: "var(--a-ink-muted)" }}
          >
            {t("review.clear")}
          </button>
        </div>

        <div className="flex items-center gap-2">
          <CloseButton onClick={onClose} />
          <button
            type="button"
            disabled={selectedLinks.length === 0 || busy}
            onClick={() => void onConfirmLinks(selectedLinks)}
            className="ak-run-btn min-h-8 cursor-pointer rounded-md px-3.5 font-medium"
            style={{ fontSize: 13 }}
          >
            {busy ? t("review.linking") : t("review.submit", { count: selectedLinks.length })}
          </button>
        </div>
      </div>
    </dialog>
  );
}
