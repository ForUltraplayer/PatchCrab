/**
 * @file InstallDialog.tsx
 * @brief GitHub 링크로 새 프로그램 설치: 저장소 확인 → 설치 계획과 확인 → 진행 → 결과
 */
import { useEffect, useRef, useState, type ReactNode } from "react";
import { CheckCircle2, AlertTriangle, XCircle } from "lucide-react";
import { cancelUpdateRun, executeInstallPlan, inspectRepo, openExternalUrl, pickFolder, prepareInstallPlan } from "../api.ts";
import { allConfirmed, consentFor, findingCautions, foundInstaller, mergeRequired, needsConfirmation, planCautions, replanRequest } from "../flow.ts";
import { formatDateShort, safeHttpsUrl } from "../format.ts";
import { errorText, messageText, t } from "../i18n.ts";
import type {
  Caution,
  ConsentKind,
  InstallPlan,
  InstallRequest,
  InstallResult,
  InstallRunPayload,
  RepoInspection,
  RequiredConsent,
  UpdateProgressEvent,
} from "../types.ts";
import { ActionButton, Banner, CloseButton, PathText } from "./DialogParts.tsx";
import { ConsentChecks, Facts, FailureDetails, FlowDialog, NextStep, RunProgress } from "./FlowParts.tsx";
import { formatBytes } from "./UpdateItemCard.tsx";
import { PinCheck, VersionPicker } from "./VersionPicker.tsx";

/** 설치할 폴더를 고를 수 있는 파일 */
const FOLDER_KINDS = ["portable_zip", "portable_exe", "portable_tar", "app_image"];

interface InstallDialogProps {
  open: boolean;
  /** 찾기 화면에서 고른 저장소. 이름이 같아도 번호가 다르면 다른 저장소이므로 설치하지 않는다. */
  preset: { repo: string; repoId: number } | null;
  linux: boolean;
  progress: UpdateProgressEvent | null;
  onClose: () => void;
  onFinished: (payload: InstallRunPayload) => void;
  /** 저장된 목록을 다시 읽는다. */
  onReload: () => Promise<boolean>;
  /** 실행이 끝나거나 실패하면 진행 상황을 지운다. */
  onRunEnd: () => void;
  onShowApp: (appId: string) => void;
}

export function InstallDialog({ open, preset, linux, progress, onClose, onFinished, onReload, onRunEnd, onShowApp }: InstallDialogProps) {
  const [repo, setRepo] = useState("");
  const [expectedId, setExpectedId] = useState<number | null>(null);
  const [choosing, setChoosing] = useState(false);
  const [pin, setPin] = useState(false);
  const [inspection, setInspection] = useState<RepoInspection | null>(null);
  const [asset, setAsset] = useState("");
  const [dir, setDir] = useState("");
  const [reason, setReason] = useState("");
  const [plan, setPlan] = useState<InstallPlan | null>(null);
  const [required, setRequired] = useState<RequiredConsent[]>([]);
  const [ticked, setTicked] = useState<Set<ConsentKind>>(new Set());
  const [result, setResult] = useState<InstallResult | null>(null);
  /** 설치했지만 목록을 다시 읽지 못했다. 다시 읽기 전에는 목록에서 보여 줄 수 없다. */
  const [unlisted, setUnlisted] = useState(false);
  const [working, setWorking] = useState<"inspect" | "plan" | "run" | "reload" | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** 받아 보니 설치 파일이라 새로 만든 계획을 확인받는 중 */
  const [installer, setInstaller] = useState<ReturnType<typeof foundInstaller>>(null);
  /** 늦게 온 이전 답이 새 입력의 화면을 덮지 않게 한다. */
  const requestRef = useRef(0);
  const runningRef = useRef(false);

  const clearPlan = () => {
    setPlan(null);
    setResult(null);
    setUnlisted(false);
    setRequired([]);
    setTicked(new Set());
    setInstaller(null);
  };

  const showPlan = (next: InstallPlan) => {
    clearPlan();
    setPlan(next);
    setRequired(next.required_options);
  };

  const reset = () => {
    requestRef.current += 1;
    setRepo("");
    setExpectedId(null);
    setChoosing(false);
    setPin(false);
    setInspection(null);
    setAsset("");
    setDir("");
    setReason("");
    clearPlan();
    setWorking(null);
    setError(null);
  };

  const close = () => {
    if (runningRef.current) return;
    reset();
    onClose();
  };

  const ask = async <T,>(kind: "inspect" | "plan" | "reload", work: () => Promise<T>, done: (value: T) => void) => {
    const request = ++requestRef.current;
    setWorking(kind);
    setError(null);
    try {
      const value = await work();
      if (request === requestRef.current) done(value);
    } catch (err) {
      if (request === requestRef.current) setError(errorText(err));
    } finally {
      if (request === requestRef.current) setWorking(null);
    }
  };

  const check = (request: InstallRequest) =>
    ask(
      "inspect",
      () => inspectRepo(request),
      (found) => {
        setInspection(found);
        setAsset("");
        // 최신이 아닌 버전을 골랐으면 다음 확인에서 바로 업데이트하라고 하지 않게 고정을 미리 켜 둔다.
        setPin(Boolean(found.requested_tag) && found.requested_tag !== found.latest_release?.tag_name);
        clearPlan();
      },
    );

  // 찾기 화면에서 열면 고른 저장소를 바로 확인한다. 목록의 값은 저장소 이름과 번호만 쓴다.
  useEffect(() => {
    if (!open || !preset) return;
    setRepo(preset.repo);
    setExpectedId(preset.repoId);
    void check({ repo: preset.repo, expected_repo_id: preset.repoId });
  }, [open, preset]);

  const usable = inspection?.assets.filter((a) => a.usable) ?? [];
  const chosen = usable.find((a) => a.name === (asset || inspection?.recommended_asset));
  const packageName = inspection?.package ?? "";
  const latestTag = inspection?.latest_release?.tag_name ?? (inspection?.requested_tag ? null : inspection?.release?.tag_name);
  const folderChoice = Boolean(chosen?.kind && FOLDER_KINDS.includes(chosen.kind));

  const review = () =>
    ask(
      "plan",
      () =>
        prepareInstallPlan({
          repo: inspection?.repo.full_name ?? repo.trim(),
          tag: inspection?.requested_tag ?? null,
          package: packageName || null,
          asset: asset || null,
          dir: folderChoice ? dir.trim() || null : null,
          reason: reason.trim() || null,
          expected_repo_id: expectedId,
          pin: Boolean(inspection?.requested_tag) && pin,
        }),
      showPlan,
    );

  const usePortable = (current: InstallPlan, zip: string) =>
    ask(
      "plan",
      () => prepareInstallPlan({ ...replanRequest(current, "portable", zip), dir: dir.trim() || null }),
      (next) => {
        setAsset(zip);
        showPlan(next);
      },
    );

  const run = async () => {
    if (!plan || runningRef.current) return;
    runningRef.current = true;
    setWorking("run");
    setCancelling(false);
    setError(null);
    setResult(null);
    try {
      const payload = await executeInstallPlan(plan.plan_id, consentFor(required, ticked));
      onFinished(payload);
      if (needsConfirmation(payload.result)) setRequired((shown) => mergeRequired(shown, payload.result.required_options));
      setResult(payload.result);
      const found = foundInstaller(payload.result);
      setUnlisted(payload.snapshot === null && !found);
      if (found) {
        // 앞서 한 확인은 폴더에 두는 설치에 대한 것이므로 넘기지 않고, 새 계획의 확인을 처음부터 받는다.
        showPlan(await prepareInstallPlan(replanRequest(plan, "installer", found.file)));
        setInstaller(found);
      }
    } catch (err) {
      setError(errorText(err));
    } finally {
      runningRef.current = false;
      setWorking(null);
      onRunEnd();
    }
  };

  const confirming = result !== null && needsConfirmation(result);
  const stage = working === "run" ? "running" : result && !confirming ? "result" : plan ? "plan" : "find";
  const present = inspection?.installed.find((m) => m.matched_by === "repo" && !m.files_missing);
  /** 여기에서 설치할 수 없는 저장소 */
  const refused = Boolean(present) || (inspection?.cautions.some((c) => c.code === "own_repo" || c.code === "repo_mismatch") ?? false);

  const primary =
    stage === "find" && inspection && usable.length > 0 && !refused ? (
      <ActionButton data-testid="install-review" className="ak-run-btn" disabled={working !== null || !chosen} onClick={() => void review()}>
        {working === "plan" ? t("common.checking") : t("install.review")}
      </ActionButton>
    ) : stage === "plan" && plan && !plan.block_code ? (
      <ActionButton data-testid="install-run" className="ak-run-btn" disabled={working !== null || !allConfirmed(required, ticked)} onClick={() => void run()}>
        {t(installer ? "install.run_installer" : "install.run")}
      </ActionButton>
    ) : stage === "result" && result?.app_id && unlisted ? (
      <ActionButton data-testid="install-reload" className="ak-run-btn" disabled={working !== null} onClick={() => void ask("reload", onReload, (listed) => setUnlisted(!listed))}>
        {working === "reload" ? t("common.checking") : t("install.reload_list")}
      </ActionButton>
    ) : stage === "result" && result?.app_id ? (
      <ActionButton
        data-testid="install-show"
        className="ak-run-btn"
        onClick={() => {
          const id = result.app_id!;
          close();
          onShowApp(id);
        }}
      >
        {t("install.show_in_list")}
      </ActionButton>
    ) : stage === "result" ? (
      <ActionButton data-testid="install-retry" className="ak-run-btn" onClick={clearPlan}>
        {t("install.retry")}
      </ActionButton>
    ) : null;

  const footer =
    stage === "running" ? (
      progress && !progress.cancellable ? (
        <span style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>{t("update.not_cancellable")}</span>
      ) : (
        <ActionButton
          data-testid="install-cancel"
          disabled={cancelling}
          onClick={() => {
            setCancelling(true);
            void cancelUpdateRun();
          }}
        >
          {cancelling ? t("update.cancelling") : t("common.cancel")}
        </ActionButton>
      )
    ) : (
      <>
        <CloseButton onClick={close} />
        {stage === "plan" && <ActionButton onClick={clearPlan}>{t("install.back")}</ActionButton>}
        {primary}
      </>
    );

  return (
    <FlowDialog
      open={open}
      title={t("install.title")}
      testId="install-dialog"
      locked={stage === "running"}
      error={error}
      onDismissError={() => setError(null)}
      onClose={close}
      footer={footer}
    >
      {stage === "find" && (
        <>
          <form
            className="flex items-end gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (repo.trim() && working === null) void check({ repo: repo.trim(), expected_repo_id: expectedId });
            }}
          >
            <label className="flex min-w-0 flex-1 flex-col gap-1">
              <span className="font-medium">{t("install.repo")}</span>
              <input
                type="text"
                data-testid="install-repo"
                value={repo}
                spellCheck={false}
                onChange={(e) => {
                  requestRef.current += 1;
                  setRepo(e.target.value);
                  setExpectedId(null);
                  setChoosing(false);
                  setInspection(null);
                  setWorking(null);
                  setError(null);
                }}
                placeholder={t("install.repo_placeholder")}
                className="h-8 w-full rounded-md px-2.5"
                style={{ backgroundColor: "var(--a-bg)", border: "1px solid var(--a-border-strong)", color: "var(--a-ink)" }}
              />
            </label>
            <ActionButton type="submit" data-testid="install-check" className={inspection ? "" : "ak-run-btn"} disabled={!repo.trim() || working !== null}>
              {working === "inspect" ? t("common.checking") : t("install.check")}
            </ActionButton>
          </form>
          {inspection && (
            <Findings
              found={inspection}
              linux={linux}
              chosen={chosen}
              asset={asset}
              busy={working !== null}
              refused={refused}
              packageName={packageName}
              versions={
                refused ? null : choosing || inspection.requested_tag ? (
                  <>
                    <VersionPicker
                      target={inspection.repo.full_name}
                      packageName={packageName || null}
                      value={inspection.requested_tag ?? ""}
                      empty={latestTag ? t("version_pick.latest", { version: latestTag }) : t("version_pick.latest_only")}
                      disabled={working !== null}
                      onChange={(tag) => void check({ repo: inspection.repo.full_name, package: packageName || null, tag: tag || null, expected_repo_id: expectedId })}
                    />
                    {inspection.requested_tag && inspection.release && <PinCheck checked={pin} disabled={working !== null} onChange={setPin} />}
                  </>
                ) : (
                  <button type="button" data-testid="install-versions" className="ak-link self-start" disabled={working !== null} onClick={() => setChoosing(true)}>
                    {t("action.choose_version")}
                  </button>
                )
              }
              onPackage={(name) => void check({ repo: inspection.repo.full_name, package: name, expected_repo_id: expectedId })}
              onAsset={setAsset}
              onShowApp={(id) => {
                close();
                onShowApp(id);
              }}
            />
          )}
          {inspection && usable.length > 0 && !refused && (
            <>
              {folderChoice && (
                <div className="flex items-end gap-2">
                  <label className="flex min-w-0 flex-1 flex-col gap-1">
                    <span className="font-medium">{t("install.folder")}</span>
                    <input
                      type="text"
                      data-testid="install-folder"
                      value={dir}
                      spellCheck={false}
                      disabled={working !== null}
                      onChange={(e) => setDir(e.target.value)}
                      placeholder={t("install.folder_default")}
                      className="h-8 w-full rounded-md px-2.5"
                      style={{ backgroundColor: "var(--a-bg)", border: "1px solid var(--a-border-strong)", color: "var(--a-ink)" }}
                    />
                  </label>
                  <ActionButton
                    disabled={working !== null}
                    onClick={() => {
                      const request = requestRef.current;
                      void pickFolder().then((picked) => picked && request === requestRef.current && setDir(picked));
                    }}
                  >
                    {t("install.folder_pick")}
                  </ActionButton>
                </div>
              )}
              <label className="flex flex-col gap-1">
                <span className="font-medium">{t("install.reason")}</span>
                <input
                  type="text"
                  data-testid="install-reason"
                  value={reason}
                  disabled={working !== null}
                  onChange={(e) => setReason(e.target.value)}
                  className="h-8 w-full rounded-md px-2.5"
                  style={{ backgroundColor: "var(--a-bg)", border: "1px solid var(--a-border-strong)", color: "var(--a-ink)" }}
                />
              </label>
            </>
          )}
        </>
      )}

      {stage === "plan" && plan && (
        <>
          <div className="font-semibold break-words" style={{ fontSize: 15 }}>
            {plan.name} {plan.version}
          </div>
          {installer && (
            <Banner
              data-testid="install-found-installer"
              role="status"
              actions={
                installer.zip && (
                  <ActionButton small data-testid="install-use-zip" disabled={working !== null} onClick={() => void usePortable(plan, installer.zip!)}>
                    {t("install.use_zip")}
                  </ActionButton>
                )
              }
            >
              <div className="font-semibold">{t("install.found_installer")}</div>
              <div>{t("install.found_installer_hint")}</div>
            </Banner>
          )}
          {plan.block_code ? (
            <Banner data-testid="install-blocked" role="alert">
              <div>{messageText(plan.blocked_reason_i18n, plan.blocked_reason)}</div>
              {plan.next_action && <div>{messageText(plan.next_action_i18n, plan.next_action)}</div>}
            </Banner>
          ) : (
            <>
              <Facts
                facts={[
                  plan.asset && { label: t("install.file"), value: <><PathText path={plan.asset.name} /> ({formatBytes(plan.asset.size)})</> },
                  {
                    label: t("install.folder"),
                    testId: "plan-folder",
                    value: plan.target_dir ? <PathText path={plan.target_dir} /> : t("install.folder_installer"),
                  },
                  plan.elevation && {
                    label: t("install.admin"),
                    value: plan.elevation === "not_needed" ? t("install.admin_none") : t(`elevation_need.${plan.elevation}`),
                  },
                  {
                    label: t("install.checksum"),
                    value: plan.verification?.expected_sha256 ? "SHA-256" : t("install.no_checksum"),
                    warn: !plan.verification?.expected_sha256,
                  },
                  plan.pin && { label: t("pin.section"), value: t("pin.after"), testId: "plan-pin" },
                  plan.reason ? { label: t("setup.reason"), value: plan.reason } : null,
                ]}
              />
              <Cautions cautions={planCautions(plan.cautions)} />
              {confirming && (
                <p data-testid="install-downloaded" role="status" className="m-0 font-semibold">
                  {t("install.downloaded")}
                </p>
              )}
              <ConsentChecks title={t("install.confirm_heading")} required={required} ticked={ticked} disabled={false} onChange={setTicked} />
            </>
          )}
        </>
      )}

      {stage === "running" && plan && <RunProgress title={t("install.installing", { name: plan.name })} progress={progress} />}

      {stage === "result" && result && <Result result={result} />}
      {stage === "result" && unlisted && (
        <Banner data-testid="install-unlisted" role="alert">
          {t("install.list_not_refreshed")}
        </Banner>
      )}
    </FlowDialog>
  );
}

function Cautions({ cautions }: { cautions: Caution[] }) {
  if (cautions.length === 0) return null;
  return (
    <Banner data-testid="cautions" tone={cautions.some((c) => c.code === "repo_mismatch") ? "error" : "warning"}>
      {cautions.map((c) => (
        <div key={c.code}>{messageText(c.message_i18n, c.message)}</div>
      ))}
    </Banner>
  );
}

function Findings({
  found,
  linux,
  chosen,
  asset,
  busy,
  refused,
  packageName,
  versions,
  onPackage,
  onAsset,
  onShowApp,
}: {
  found: RepoInspection;
  linux: boolean;
  chosen: RepoInspection["assets"][number] | undefined;
  asset: string;
  busy: boolean;
  /** 설치할 수 없는 저장소라 파일을 고를 것이 없음 */
  refused: boolean;
  packageName: string;
  /** 버전을 고르는 칸이나 그것을 여는 단추 */
  versions: ReactNode;
  onPackage: (name: string) => void;
  onAsset: (name: string) => void;
  onShowApp: (appId: string) => void;
}) {
  const { repo, release } = found;
  const href = safeHttpsUrl(repo.html_url);
  const usable = found.assets.filter((a) => a.usable);
  const sure = found.installed.some((m) => m.matched_by === "repo");
  const sameRepo = found.installed.some((m) => m.matched_by === "same_repo");
  const heading = sure ? "install.installed" : sameRepo ? "install.same_repo_heading" : "install.same_name_heading";
  const checksum = chosen?.sha256 || (chosen && chosen.name === found.recommended_asset ? found.verification?.expected_sha256 : null);
  return (
    <div className="flex flex-col gap-3" data-testid="findings">
      <div>
        {href ? (
          <button type="button" className="ak-link font-semibold" onClick={() => void openExternalUrl(href)}>
            {repo.full_name}
          </button>
        ) : (
          <span className="font-semibold break-all">{repo.full_name}</span>
        )}
        {repo.description && (
          <p className="m-0 break-words" style={{ color: "var(--a-ink-muted)" }}>
            {repo.description.content}
          </p>
        )}
        <p className="m-0 tabular-nums" style={{ fontSize: 12, color: "var(--a-ink-subtle)" }}>
          ★{repo.stars.toLocaleString()}
          {repo.license ? ` · ${repo.license}` : ""}
          {repo.pushed_at ? ` · ${t("install.pushed")} ${formatDateShort(repo.pushed_at)}` : ""}
        </p>
      </div>

      {found.installed.length > 0 && (
        <Banner tone="plain" icon={null} data-testid="installed-match">
          <div className="font-semibold">{t(heading)}</div>
          {found.installed.map((match) => (
            <div key={match.app_id}>
              <button type="button" className="ak-link" onClick={() => onShowApp(match.app_id)}>
                {match.name}
              </button>
              {match.version ? ` ${match.version}` : ""}
              {match.matched_by === "name" && (sure || sameRepo) ? ` (${t("install.same_name")})` : ""}
            </div>
          ))}
        </Banner>
      )}

      <Cautions cautions={findingCautions(found.cautions)} />

      {found.packages.length > 1 && (
        <label className="flex flex-col gap-1">
          <span className="font-medium">{t("install.package")}</span>
          <select data-testid="install-package" className="ak-select w-full" disabled={busy} value={packageName} onChange={(e) => e.target.value && onPackage(e.target.value)}>
            <option value="">{t("install.pick")}</option>
            {found.packages.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
        </label>
      )}

      {versions}

      {usable.length > 1 && !refused && (
        <label className="flex flex-col gap-1">
          <span className="font-medium">{t("install.file")}</span>
          <select data-testid="install-asset" className="ak-select w-full" disabled={busy} value={asset || found.recommended_asset || ""} onChange={(e) => onAsset(e.target.value)}>
            <option value="">{t("install.pick")}</option>
            {usable.map((a) => (
              <option key={a.name} value={a.name}>
                {a.name} ({formatBytes(a.size)})
              </option>
            ))}
          </select>
        </label>
      )}

      <Facts
        facts={[
          {
            label: found.requested_tag ? t("version_pick.label") : t("install.latest"),
            testId: "finding-release",
            value: !release
              ? t("install.no_release")
              : release.age_days === null || release.age_days === undefined
                ? release.tag_name
                : t("install.release_age", { version: release.tag_name, count: release.age_days }),
            warn: !release || found.is_recent,
          },
          release && {
            label: t("install.this_pc"),
            testId: "finding-file",
            value: chosen?.kind ? t(`asset_kind.${chosen.kind}`) : usable.length === 0 ? t("install.no_file") : t("install.pick"),
            warn: usable.length === 0,
          },
          chosen?.elevation && {
            label: t("install.admin"),
            value: chosen.elevation === "not_needed" ? t("install.admin_none") : t(`elevation_need.${chosen.elevation}`),
          },
          chosen && { label: t("install.checksum"), value: checksum ? "SHA-256" : t("install.no_checksum"), warn: !checksum, testId: "finding-checksum" },
          chosen && {
            label: t("install.signature"),
            value: !linux ? t("install.signature_later") : found.signature_files.length > 0 ? t("install.signature_file") : t("install.signature_none"),
          },
        ]}
      />
    </div>
  );
}

function Result({ result }: { result: InstallResult }) {
  const ok = result.outcome === "succeeded";
  const failed = result.outcome === "failed";
  const Icon = ok ? CheckCircle2 : failed ? XCircle : AlertTriangle;
  return (
    <div className="flex flex-col gap-2.5" data-testid="install-result" data-outcome={result.outcome}>
      <div role="status" className="flex items-start gap-2">
        <Icon aria-hidden="true" size={18} className="mt-0.5 shrink-0" style={{ color: ok ? "var(--a-accent)" : failed ? "var(--a-check)" : "var(--a-recent)" }} />
        <span className="min-w-0 break-words font-semibold">{messageText(result.reason_i18n, result.reason)}</span>
      </div>
      {result.location && (
        <div style={{ color: "var(--a-ink-muted)" }}>
          <PathText path={result.location} />
        </div>
      )}
      {result.warnings.map((warning) => (
        <div key={warning.code} style={{ color: "var(--a-recent)" }}>
          {messageText(warning)}
        </div>
      ))}
      {result.failure && <FailureDetails failure={result.failure} reason={result.reason_i18n} />}
      <NextStep result={result} />
    </div>
  );
}
