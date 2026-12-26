/**
 * @file DialogParts.tsx
 * @brief 대화상자와 상세가 함께 쓰는 안내 띠 · 오류 · 단추 · 경로 · 이름 목록
 */
import { Fragment, useState, type ComponentProps, type ReactNode } from "react";
import { AlertTriangle, ChevronDown, FolderOpen, XCircle } from "lucide-react";
import { openAppFolder } from "../api.ts";
import { errorText, t } from "../i18n.ts";

export function ActionButton({ small = false, className = "", ...props }: ComponentProps<"button"> & { small?: boolean }) {
  return <button type="button" {...props} className={`ak-btn ${small ? "ak-btn-sm" : ""} ${className}`} />;
}

/** 창을 닫는 단추. 어느 창에서나 같은 모양으로 둔다. */
export function CloseButton(props: ComponentProps<"button">) {
  return <ActionButton {...props}>{t("common.close")}</ActionButton>;
}

const TONES = {
  warning: { bg: "var(--a-banner-bg)", border: "var(--a-banner-border)", icon: "var(--a-recent)" },
  error: { bg: "var(--a-error-bg)", border: "var(--a-error-border)", icon: "var(--a-check)" },
  plain: { bg: "var(--a-surface-subtle)", border: "var(--a-border)", icon: "var(--a-ink-muted)" },
};

/** 안내 띠. 좁은 창에서는 단추가 모두 글 아래로 내려간다. */
export function Banner({
  tone = "warning",
  icon,
  actions,
  children,
  className = "",
  ...props
}: ComponentProps<"div"> & { tone?: keyof typeof TONES; icon?: ReactNode; actions?: ReactNode }) {
  const { bg, border, icon: color } = TONES[tone];
  return (
    <div
      {...props}
      className={`ak-banner rounded-md px-3.5 py-2.5 ${className}`}
      style={{ backgroundColor: bg, border: `1px solid ${border}`, fontSize: 13 }}
    >
      <div className="ak-banner-text flex items-start gap-2">
        {icon !== null && (
          <span className="mt-0.5 shrink-0" style={{ color }}>
            {icon ?? <AlertTriangle aria-hidden="true" size={15} />}
          </span>
        )}
        <div className="min-w-0 flex-1 break-words">{children}</div>
      </div>
      {actions && <div className="ak-banner-actions">{actions}</div>}
    </div>
  );
}

/** 창 뒤의 본문은 가려지므로 창에서 생긴 오류는 창 안에 표시한다. */
export function DialogError({ error, onDismiss, testId }: { error: string | null; onDismiss: () => void; testId: string }) {
  if (!error) return null;
  return (
    <div
      role="alert"
      data-testid={testId}
      className="flex shrink-0 items-start justify-between gap-3 px-5 py-2.5"
      style={{ backgroundColor: "var(--a-error-bg)", borderBottom: "1px solid var(--a-error-border)", fontSize: 13 }}
    >
      <span className="inline-flex min-w-0 items-start gap-2">
        <XCircle aria-hidden="true" size={15} className="mt-0.5 shrink-0" style={{ color: "var(--a-check)" }} />
        <span className="min-w-0 break-words">{error}</span>
      </span>
      <button
        type="button"
        onClick={onDismiss}
        className="shrink-0 cursor-pointer border-0 bg-transparent underline"
        style={{ fontSize: 13, color: "var(--a-check)" }}
      >
        {t("update.dismiss_error")}
      </button>
    </div>
  );
}

/** 경로와 파일 이름은 폴더 구분자에서 먼저 줄을 바꾼다. */
export function PathText({ path }: { path: string }) {
  return (
    <span className="ak-path">
      {path.split(/(?<=[\\/])/).map((part, i) => (
        <Fragment key={i}>
          {i > 0 && <wbr />}
          {part}
        </Fragment>
      ))}
    </span>
  );
}

/** 누르면 그 프로그램의 카드로 이동하는 이름들. 많으면 앞의 몇 개만 보여 주고 나머지는 눌러서 편다. */
export function NameLinks({
  apps,
  onShow,
  ...props
}: Omit<ComponentProps<"span">, "children"> & {
  apps: readonly { app_id: string; app_name: string; detail?: string }[];
  onShow: (appId: string) => void;
}) {
  const [all, setAll] = useState(false);
  const shown = all || apps.length <= 4 ? apps : apps.slice(0, 3);
  return (
    <span {...props} className="ak-names">
      {shown.map((app) => (
        <span key={app.app_id}>
          <button type="button" title={t("update.show_item", { name: app.app_name })} onClick={() => onShow(app.app_id)} className="ak-link">
            {app.app_name}
          </button>
          {app.detail && ` (${app.detail})`}
        </span>
      ))}
      {shown.length < apps.length && (
        <button type="button" onClick={() => setAll(true)} className="ak-link">
          {t("common.and_more", { count: apps.length - shown.length })}
        </button>
      )}
    </span>
  );
}

/** 창 안에 스크롤을 하나 더 만들지 않도록, 긴 목록은 앞부분만 보여 주고 눌러서 편다. */
export function MoreList({ children, first = 5, ...props }: Omit<ComponentProps<"ul">, "children"> & { children: ReactNode[]; first?: number }) {
  const [all, setAll] = useState(false);
  const rest = children.length - first;
  return (
    <>
      <ul {...props} className="m-0 list-none p-0">
        {all || rest <= 1 ? children : children.slice(0, first)}
      </ul>
      {!all && rest > 1 && (
        <button type="button" onClick={() => setAll(true)} className="ak-link inline-flex items-center gap-1 self-start">
          <ChevronDown aria-hidden="true" size={13} />
          {t("common.show_rest", { count: rest })}
        </button>
      )}
    </>
  );
}

/** `leftover`는 삭제된 프로그램이 남긴 폴더이다. 열 경로는 앱이 기록에서 정한다. */
export function OpenFolderButton({ appId, leftover }: { appId: string; leftover: boolean }) {
  const [error, setError] = useState("");
  return (
    <span className="inline-flex flex-wrap items-center gap-2">
      <ActionButton small onClick={() => openAppFolder(appId, leftover).then(() => setError(""), (err) => setError(errorText(err)))}>
        <FolderOpen aria-hidden="true" size={12} />
        <span>{t("common.open_folder")}</span>
      </ActionButton>
      <span role="status" style={{ fontSize: 12, color: "var(--a-check)" }}>
        {error}
      </span>
    </span>
  );
}
