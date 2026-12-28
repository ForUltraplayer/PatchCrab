/**
 * @file CloseRunning.tsx
 * @brief 실행 중인 프로그램 닫기 요청 · 대답 대기 · 강제 종료 확인(업데이트 창과 삭제 창이 함께 사용)
 */
import { useEffect, useRef, useState } from "react";
import { closeRunningApp, forceCloseApp, getQaExtras, listenCloseProgress, stopCloseWait } from "../api.ts";
import { errorText, messageText, t } from "../i18n.ts";
import type { CloseBlock, CloseOutcome, ClosePhase, RunningProcess } from "../types.ts";
import { restarters } from "../updateRun.ts";
import { ActionButton } from "./DialogParts.tsx";

/** 닫기 단추를 누른 프로그램의 상태. 닫힌 프로그램은 목록에서 빠진다. */
export type CloseView =
  /** `force`는 기다리기를 멈추고 강제 종료 확인으로 넘어가는 중이라는 뜻이다. */
  | { step: "closing"; phase: ClosePhase; force: boolean }
  | { step: "open" | "confirm" | "forcing"; phase: ClosePhase | null; remaining: RunningProcess[] }
  | { step: "refused"; block: CloseBlock }
  | { step: "error"; text: string };

export interface CloseTarget {
  app_id: string;
  app_name: string;
  running_processes: string[];
  close_block?: CloseBlock | null;
  running?: RunningProcess[];
}

export interface Closer {
  views: Record<string, CloseView>;
  busy: boolean;
  request: (appIds: string[]) => void;
  stop: (appId: string, force: boolean) => void;
  confirm: (appId: string, open: boolean) => void;
  force: (appId: string) => void;
  reset: () => void;
}

/** `onClosed`는 하나라도 닫혔을 때 한 번 부른다. */
export function useCloser(forUpdate: boolean, onClosed: (closed: CloseOutcome[]) => void): Closer {
  const [views, setViews] = useState<Record<string, CloseView>>({});
  const onClosedRef = useRef(onClosed);
  onClosedRef.current = onClosed;

  const change = (appId: string, next: (prev: CloseView | undefined) => CloseView | undefined) =>
    setViews((prev) => {
      const view = next(prev[appId]);
      const rest = Object.fromEntries(Object.entries(prev).filter(([id]) => id !== appId));
      return view ? { ...rest, [appId]: view } : rest;
    });

  useEffect(() => {
    let unlisten = () => {};
    let active = true;
    void listenCloseProgress((p) =>
      change(p.app_id, (prev) => (prev?.step === "closing" ? { ...prev, phase: p.phase } : prev)),
    ).then((fn) => {
      if (active) unlisten = fn;
      else fn();
    });
    return () => {
      active = false;
      unlisten();
    };
  }, []);

  const settle = async (appId: string, work: Promise<CloseOutcome>): Promise<CloseOutcome[]> => {
    try {
      const outcome = await work;
      change(appId, (prev) => {
        if (outcome.closed) return undefined;
        if (outcome.close_block) return { step: "refused", block: outcome.close_block };
        const wantsForce = prev?.step === "closing" && prev.force;
        return { step: wantsForce ? "confirm" : "open", phase: outcome.phase, remaining: outcome.remaining };
      });
      return outcome.closed ? [outcome] : [];
    } catch (err) {
      change(appId, () => ({ step: "error", text: errorText(err) }));
      return [];
    }
  };

  const finish = async (work: Promise<CloseOutcome[]>[]) => {
    const closed = (await Promise.all(work)).flat();
    if (closed.length > 0) onClosedRef.current(closed);
  };

  return {
    // 화면 점검용 예시 상태는 자료를 읽은 뒤에 생기므로 그릴 때 합친다.
    views: { ...getQaExtras().qaClose, ...views },
    busy: Object.values(views).some((v) => v.step === "closing" || v.step === "forcing"),
    request: (appIds) => {
      appIds.forEach((id) => change(id, () => ({ step: "closing", phase: "waiting", force: false })));
      void finish(appIds.map((id) => settle(id, closeRunningApp(id, forUpdate))));
    },
    stop: (appId, force) => {
      change(appId, (prev) => (prev?.step === "closing" ? { ...prev, force } : prev));
      void stopCloseWait(appId);
    },
    confirm: (appId, open) =>
      change(appId, (prev) =>
        prev?.step === "open" || prev?.step === "confirm" ? { ...prev, step: open ? "confirm" : "open" } : prev,
      ),
    force: (appId) => {
      const view = views[appId];
      if (view?.step !== "confirm") return;
      change(appId, () => ({ ...view, step: "forcing" }));
      void finish([settle(appId, forceCloseApp(appId, forUpdate, view.remaining))]);
    },
    reset: () => setViews({}),
  };
}

function SmallButton({
  danger = false,
  focusFirst = false,
  disabled = false,
  onClick,
  children,
}: {
  danger?: boolean;
  focusFirst?: boolean;
  disabled?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <ActionButton
      small
      autoFocus={focusFirst}
      disabled={disabled}
      onClick={onClick}
      // 마우스로 눌러 온 초점도 테두리로 보여, Enter를 누르면 취소된다는 것을 알 수 있게 한다.
      className={focusFirst ? "ak-focus-shown" : ""}
      style={danger ? { backgroundColor: "var(--a-check)", borderColor: "var(--a-check)", color: "var(--a-surface)" } : undefined}
    >
      {children}
    </ActionButton>
  );
}

/** 프로그램 하나의 닫기 상태와 단추. `label`은 처음에 보이는 단추의 이름이다. */
export function CloseControl({
  target,
  closer,
  label,
  disabled = false,
}: {
  target: CloseTarget;
  closer: Closer;
  label: string;
  disabled?: boolean;
}) {
  const { app_id: id, app_name: name } = target;
  const view = closer.views[id];
  const { parents, services } = restarters([...(target.running ?? []), ...(view && "remaining" in view ? view.remaining : [])]);
  // 창을 닫아서는 끝나지 않는 이유는 닫기 단추보다 먼저 읽혀야 한다.
  const guidance = (
    <>
      {services && (
        <p data-testid="close-service" data-warning className="m-0 break-words">
          {t("close.service", { service: services })}
        </p>
      )}
      {parents && (
        <p data-testid="close-parent" data-warning className="m-0 break-words">
          {messageText({ code: "next_close_parent", params: { parent: parents } })}
        </p>
      )}
    </>
  );
  if (view?.step === "refused" || target.close_block) {
    const block = view?.step === "refused" ? view.block : target.close_block!;
    const users = [...new Set(target.running?.flatMap((p) => p.started_by ?? []))];
    return (
      <div className="flex flex-col gap-1.5">
        {guidance}
        {/* 서비스라서 닫지 않는다는 말은 위의 문장에 서비스 이름과 함께 있다. */}
        {!(block === "service" && services) && (
          <p className="m-0">
            {t(`close_block.${block}`)}
            {users.length > 0 && ` ${t("close_used_by", { names: users.join(", ") })}`}
          </p>
        )}
      </div>
    );
  }
  if (!view || view.step === "error") {
    return (
      <div className="flex flex-col items-start gap-1.5">
        {guidance}
        {view && (
          <p role="alert" className="m-0 break-words" style={{ color: "var(--a-check)" }}>
            {view.text}
          </p>
        )}
        <SmallButton disabled={disabled} onClick={() => closer.request([id])}>
          {label}
        </SmallButton>
      </div>
    );
  }
  const status =
    view.step === "forcing"
      ? t("close.forcing")
      : view.step === "confirm"
        ? t("close.confirm", { name })
        : view.step === "closing"
          ? t(`close_phase.${view.phase}`)
          : view.phase === "no_window"
            ? t("close_phase.no_window")
            : t("close.still_open");
  return (
    <div className="flex flex-col gap-1.5">
      {guidance}
      {view.step === "closing" && <progress aria-label={t("close.waiting_label", { name })} className="ak-progress h-1.5 w-full" />}
      <p
        role={view.step === "confirm" ? "alert" : "status"}
        className="m-0 break-words"
        style={view.step === "confirm" ? { color: "var(--a-check)", fontWeight: 600 } : undefined}
      >
        {status}
      </p>
      {/* 확인 단계로 바뀔 때 방금 누른 오른쪽 자리에 취소가 오게 해, 두 번 눌러도 강제 종료되지 않게 한다. */}
      <div className="flex flex-wrap gap-2">
        {view.step === "closing" && (
          <>
            <SmallButton onClick={() => closer.stop(id, false)}>{t("close.stop_waiting")}</SmallButton>
            {view.phase !== "waiting" && (
              <SmallButton onClick={() => closer.stop(id, true)}>{t("close.force_open")}</SmallButton>
            )}
          </>
        )}
        {view.step === "open" && (
          <>
            <SmallButton onClick={() => closer.request([id])}>{t("close.again")}</SmallButton>
            <SmallButton onClick={() => closer.confirm(id, true)}>{t("close.force_open")}</SmallButton>
          </>
        )}
        {view.step === "confirm" && (
          <>
            <SmallButton danger onClick={() => closer.force(id)}>
              {t("close.force")}
            </SmallButton>
            <SmallButton focusFirst onClick={() => closer.confirm(id, false)}>
              {t("common.cancel")}
            </SmallButton>
          </>
        )}
      </div>
    </div>
  );
}
