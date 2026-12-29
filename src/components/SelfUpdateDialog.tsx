/**
 * @file SelfUpdateDialog.tsx
 * @brief PatchCrab 자신의 업데이트: 새 버전 확인 → 확인 상자 → 진행 → 다시 시작이나 설치
 */
import { useEffect, useRef, useState } from "react";
import { AlertTriangle, CheckCircle2, XCircle } from "lucide-react";
import { cancelUpdateRun, executeSelfUpdate, finishSelfUpdate, openExternalUrl, prepareSelfUpdate } from "../api.ts";
import { allConfirmed, consentFor, mergeRequired, needsConfirmation, selfFinish } from "../flow.ts";
import { formatVersionForUi, safeHttpsUrl } from "../format.ts";
import { errorText, messageText, t } from "../i18n.ts";
import type { ConsentKind, RequiredConsent, SelfUpdatePlan, SelfUpdateResult, UpdateProgressEvent } from "../types.ts";
import { ActionButton, Banner, CloseButton, PathText } from "./DialogParts.tsx";
import { ConsentChecks, Facts, FlowDialog, NextStep, RunProgress } from "./FlowParts.tsx";
import { formatBytes } from "./UpdateItemCard.tsx";

interface SelfUpdateDialogProps {
  open: boolean;
  progress: UpdateProgressEvent | null;
  onClose: () => void;
  onRunEnd: () => void;
}

export function SelfUpdateDialog({ open, progress, onClose, onRunEnd }: SelfUpdateDialogProps) {
  const [plan, setPlan] = useState<SelfUpdatePlan | null>(null);
  const [required, setRequired] = useState<RequiredConsent[]>([]);
  const [ticked, setTicked] = useState<Set<ConsentKind>>(new Set());
  const [result, setResult] = useState<SelfUpdateResult | null>(null);
  const [working, setWorking] = useState<"prepare" | "run" | "finish" | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const requestRef = useRef(0);
  const runningRef = useRef(false);

  const prepare = async () => {
    const request = ++requestRef.current;
    setPlan(null);
    setResult(null);
    setTicked(new Set());
    setError(null);
    setWorking("prepare");
    try {
      const next = await prepareSelfUpdate();
      if (request !== requestRef.current) return;
      setPlan(next);
      setRequired(next.required_options);
    } catch (err) {
      if (request === requestRef.current) setError(errorText(err));
    } finally {
      if (request === requestRef.current) setWorking(null);
    }
  };

  // 받아 두었거나 바꾼 결과가 있으면 다시 확인하지 않고 마무리할 수 있게 남겨 둔다.
  useEffect(() => {
    if (open && !runningRef.current && !(result && selfFinish(result))) void prepare();
  }, [open]);

  const close = () => {
    if (!runningRef.current) onClose();
  };

  const run = async () => {
    if (!plan || runningRef.current) return;
    runningRef.current = true;
    setWorking("run");
    setCancelling(false);
    setError(null);
    setResult(null);
    try {
      const next = await executeSelfUpdate(plan.plan_id, consentFor(required, ticked));
      if (needsConfirmation(next)) setRequired((shown) => mergeRequired(shown, next.required_options));
      setResult(next);
    } catch (err) {
      setError(errorText(err));
    } finally {
      runningRef.current = false;
      setWorking(null);
      onRunEnd();
    }
  };

  const finish = async (next: "restart" | "install") => {
    setWorking("finish");
    setError(null);
    try {
      await finishSelfUpdate(next === "install");
    } catch (err) {
      setError(errorText(err));
      // 받아 둔 설치 파일이 그대로 있으면 새로 받지 않고, 없어졌으면 다시 받는다.
      if (next === "install") setResult(null);
    } finally {
      setWorking(null);
    }
  };

  const confirming = result !== null && needsConfirmation(result);
  const stage = working === "run" ? "running" : result && !confirming ? "result" : plan ? "plan" : "prepare";
  const next = result ? selfFinish(result) : null;
  const releaseHref = safeHttpsUrl(plan?.release?.html_url);

  const footer =
    stage === "running" ? (
      progress && !progress.cancellable ? (
        <span style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>{t("update.not_cancellable")}</span>
      ) : (
        <ActionButton
          data-testid="self-cancel"
          disabled={cancelling}
          onClick={() => {
            setCancelling(true);
            void cancelUpdateRun();
          }}
        >
          {cancelling ? t("update.cancelling") : t("common.cancel")}
        </ActionButton>
      )
    ) : stage === "result" && next ? (
      <>
        <ActionButton data-testid="self-later" onClick={close}>
          {t("self.later")}
        </ActionButton>
        <ActionButton data-testid="self-finish" className="ak-run-btn" disabled={working !== null} onClick={() => void finish(next)}>
          {t(next === "restart" ? "self.restart" : "self.install_close")}
        </ActionButton>
      </>
    ) : (
      <>
        <CloseButton onClick={close} />
        {(stage === "result" || (stage === "prepare" && error)) && (
          <ActionButton data-testid="self-retry" className="ak-run-btn" onClick={() => void prepare()}>
            {t("install.retry")}
          </ActionButton>
        )}
        {stage === "plan" && plan && !plan.block_code && (
          <ActionButton data-testid="self-run" className="ak-run-btn" disabled={!allConfirmed(required, ticked)} onClick={() => void run()}>
            {t("self.run")}
          </ActionButton>
        )}
      </>
    );

  return (
    <FlowDialog
      open={open}
      title={t("self.title")}
      testId="self-dialog"
      locked={stage === "running" || working === "finish"}
      error={error}
      onDismissError={() => setError(null)}
      onClose={close}
      footer={footer}
    >
      {working === "prepare" && (
        <div role="status" className="flex flex-col gap-2.5 py-2">
          <progress aria-label={t("common.checking")} className="ak-progress h-2 w-full" />
          <span>{t("common.checking")}</span>
        </div>
      )}

      {stage === "plan" && plan && (
        <>
          {plan.block_code && (
            <Banner data-testid="self-blocked" tone={plan.block_code === "up_to_date" ? "plain" : "warning"} icon={plan.block_code === "up_to_date" ? null : undefined}>
              <div>{messageText(plan.blocked_reason_i18n, plan.blocked_reason)}</div>
              {plan.next_action && <div>{messageText(plan.next_action_i18n, plan.next_action)}</div>}
            </Banner>
          )}
          <Facts
            facts={[
              {
                label: t("self.version"),
                testId: "self-version",
                value:
                  plan.update_available && plan.latest_version
                    ? `${formatVersionForUi(plan.current_version)} → ${formatVersionForUi(plan.latest_version)}`
                    : formatVersionForUi(plan.current_version),
              },
              plan.form && { label: t("self.form"), value: t(`own_form.${plan.form}`) },
              plan.asset && !plan.block_code && { label: t("install.file"), value: <><PathText path={plan.asset.name} /> ({formatBytes(plan.asset.size)})</> },
            ]}
          />
          {releaseHref && plan.block_code !== "up_to_date" && (
            <button type="button" className="ak-link self-start" onClick={() => void openExternalUrl(releaseHref)}>
              {t("common.open_release_page")}
            </button>
          )}
          {confirming && result && (
            <p role="status" className="m-0 font-semibold">
              {messageText(result.reason_i18n, result.reason)}
            </p>
          )}
          {!plan.block_code && <ConsentChecks title={t("self.confirm_heading")} required={required} ticked={ticked} disabled={false} onChange={setTicked} />}
        </>
      )}

      {stage === "running" && <RunProgress title={t("self.updating")} progress={progress} />}

      {stage === "result" && result && (
        <div className="flex flex-col gap-2.5" data-testid="self-result" data-outcome={result.outcome}>
          <div role="status" className="flex items-start gap-2">
            {next ? (
              <CheckCircle2 aria-hidden="true" size={18} className="mt-0.5 shrink-0" style={{ color: "var(--a-accent)" }} />
            ) : result.outcome === "failed" ? (
              <XCircle aria-hidden="true" size={18} className="mt-0.5 shrink-0" style={{ color: "var(--a-check)" }} />
            ) : (
              <AlertTriangle aria-hidden="true" size={18} className="mt-0.5 shrink-0" style={{ color: "var(--a-recent)" }} />
            )}
            <span className="min-w-0 break-words font-semibold">{messageText(result.reason_i18n, result.reason)}</span>
          </div>
          <NextStep result={result} />
        </div>
      )}
    </FlowDialog>
  );
}
