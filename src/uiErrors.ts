/**
 * @file uiErrors.ts
 * @brief 화면에서 처리되지 않은 오류를 로컬 로그로 넘김
 */

export interface UiError {
  kind: "error" | "rejection";
  message: string;
  stack: string | null;
}

/** 같은 오류가 반복되어 업데이트 로그를 밀어내지 않게 하는 수 */
const MAX_REPORTS = 20;

function describe(kind: UiError["kind"], cause: unknown, fallback: string): UiError {
  if (cause instanceof Error) {
    return { kind, message: `${cause.name}: ${cause.message}`, stack: cause.stack ?? null };
  }
  // 백엔드가 돌려준 오류는 코드와 값이 들어 있는 객체다.
  const text = typeof cause === "string" ? cause : (JSON.stringify(cause ?? null) ?? String(cause));
  return { kind, message: cause == null ? fallback : text, stack: null };
}

/** 서로 다른 오류를 처음 나온 순서대로 `MAX_REPORTS`개까지만 넘긴다. */
export function watchUiErrors(send: (error: UiError) => void, target: EventTarget = window): void {
  const sent = new Set<string>();
  const report = (error: UiError) => {
    const key = `${error.message}\n${error.stack ?? ""}`;
    if (sent.has(key) || sent.size >= MAX_REPORTS) return;
    sent.add(key);
    send(error);
  };
  target.addEventListener("error", (event) => {
    const { error, message } = event as ErrorEvent;
    report(describe("error", error, message ?? ""));
  });
  target.addEventListener("unhandledrejection", (event) => {
    report(describe("rejection", (event as PromiseRejectionEvent).reason, "unhandledrejection"));
  });
}
