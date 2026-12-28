/**
 * @file flow.test.ts
 * @brief 설치 · 자체 업데이트 창의 확인과 실패 표시 판정
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { allConfirmed, consentFor, failureExtra, findingCautions, mergeRequired, needsConfirmation, planCautions, selfFinish } from "./flow.ts";
import type { Caution, ConsentKind, InstallFailure, RequiredConsent } from "./types.ts";

const consent = (kind: ConsentKind, message = kind): RequiredConsent => ({ kind, option: `--allow-${kind}`, message, message_i18n: { code: message } });

test("보여 주고 고른 확인만 보낸다", () => {
  const required = [consent("recent"), consent("unverified")];
  assert.deepEqual(consentFor(required, new Set<ConsentKind>(["recent", "unsigned"])), { allow_recent: true });
  assert.equal(allConfirmed(required, new Set<ConsentKind>(["recent"])), false);
  assert.equal(allConfirmed(required, new Set<ConsentKind>(["recent", "unverified"])), true);
  assert.equal(allConfirmed([], new Set()), true);
});

test("받은 뒤의 확인을 더해도 앞서 고른 확인은 남는다", () => {
  const merged = mergeRequired([consent("recent"), consent("elevated")], [consent("unsigned")]);
  assert.deepEqual(merged.map((r) => r.kind), ["recent", "elevated", "unsigned"]);
  assert.deepEqual(consentFor(merged, new Set<ConsentKind>(["recent", "elevated", "unsigned"])), {
    allow_recent: true,
    allow_elevated: true,
    allow_unsigned: true,
  });
});

test("확인이 필요한 결과와 자체 업데이트의 마무리 방법", () => {
  assert.equal(needsConfirmation({ block_code: "confirmation_required" }), true);
  assert.equal(needsConfirmation({ block_code: null }), false);
  assert.equal(selfFinish({ outcome: "updated" }), "restart");
  assert.equal(selfFinish({ outcome: "ready_to_install" }), "install");
  assert.equal(selfFinish({ outcome: "failed" }), null);
  assert.equal(selfFinish({ outcome: "user_cancelled" }), null);
});

test("다른 자리에서 말하는 주의는 다시 적지 않는다", () => {
  const caution = (code: Caution["code"]): Caution => ({ code, message: code, message_i18n: { code } });
  const all = (["archived", "already_installed", "unverified", "recent_release", "may_elevate"] as const).map(caution);
  assert.deepEqual(findingCautions(all).map((c) => c.code), ["archived", "recent_release"]);
  assert.deepEqual(planCautions(all).map((c) => c.code), ["archived"]);
});

test("결과가 이미 말한 실패 이유와 다음 조치는 다시 적지 않는다", () => {
  const failure: InstallFailure = {
    code: "missing_component",
    source: "installer_log",
    message: "",
    message_i18n: { code: "failure_needs_component" },
    next_action: "",
    next_action_i18n: { code: "next_install_component" },
  };
  assert.deepEqual(failureExtra(failure, { code: "failure_needs_component" }, { code: "next_install_component" }), { message: null, next: null });
  assert.deepEqual(failureExtra(failure, { code: "result_app_running" }, null), {
    message: { code: "failure_needs_component" },
    next: { code: "next_install_component" },
  });
});
