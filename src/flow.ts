/**
 * @file flow.ts
 * @brief 설치와 자체 업데이트 창의 확인 상자 · 진행 · 실패 표시에 쓰는 판정
 */
import type {
  Caution,
  CautionCode,
  ConsentKind,
  InstallConsent,
  InstallFailure,
  InstallResult,
  Message,
  RequiredConsent,
  SelfUpdateResult,
} from "./types.ts";

/** 화면에 보여 주고 사용자가 고른 확인만 보낸다. */
export function consentFor(required: RequiredConsent[], ticked: ReadonlySet<ConsentKind>): InstallConsent {
  return Object.fromEntries(required.filter((r) => ticked.has(r.kind)).map((r) => [`allow_${r.kind}`, true]));
}

export function allConfirmed(required: RequiredConsent[], ticked: ReadonlySet<ConsentKind>): boolean {
  return required.every((r) => ticked.has(r.kind));
}

/** 받은 뒤에 알게 된 확인을 앞서 보여 준 것 뒤에 더한다. 같은 종류는 새 문장을 쓴다. */
export function mergeRequired(shown: RequiredConsent[], added: RequiredConsent[]): RequiredConsent[] {
  const kinds = new Set(added.map((r) => r.kind));
  return [...shown.filter((r) => !kinds.has(r.kind)), ...added];
}

/** 확인만 받으면 같은 계획을 다시 실행할 수 있는 결과 */
export function needsConfirmation(result: Pick<InstallResult | SelfUpdateResult, "block_code">): boolean {
  return result.block_code === "confirmation_required";
}

/** 성공한 자체 업데이트를 마무리하는 방법. 마무리할 것이 없으면 `null`이다. */
export function selfFinish(result: Pick<SelfUpdateResult, "outcome">): "restart" | "install" | null {
  return result.outcome === "updated" ? "restart" : result.outcome === "ready_to_install" ? "install" : null;
}

/** 화면의 다른 자리에서 이미 말하는 것은 다시 적지 않는다. */
const SHOWN_ELSEWHERE: CautionCode[] = ["already_installed", "choose_asset", "choose_package", "no_asset", "unverified", "may_elevate", "elevates"];

export function findingCautions(cautions: Caution[]): Caution[] {
  return cautions.filter((c) => !SHOWN_ELSEWHERE.includes(c.code));
}

/** 계획에서는 확인 상자가 있는 것과 막힌 이유로 적는 것을 뺀다. */
export function planCautions(cautions: Caution[]): Caution[] {
  return findingCautions(cautions).filter((c) => c.code !== "recent_release" && c.code !== "own_repo" && c.code !== "no_release");
}

/**
 * 결과의 이유와 다음 조치가 이미 말한 것은 비운다. 흔한 종료 코드로 끝난 실패는 이유 자체를 이 값으로 바꾸기 때문이다.
 */
export function failureExtra(failure: InstallFailure, reason?: Message | null, next?: Message | null) {
  return {
    message: reason?.code === failure.message_i18n.code ? null : failure.message_i18n,
    next: next?.code === failure.next_action_i18n.code ? null : failure.next_action_i18n,
  };
}
