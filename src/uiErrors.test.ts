/**
 * @file uiErrors.test.ts
 * @brief 처리되지 않은 화면 오류를 로그로 넘기는 시험(`npm test`)
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { type UiError, watchUiErrors } from "./uiErrors.ts";

function watch() {
  const target = new EventTarget();
  const sent: UiError[] = [];
  watchUiErrors((error) => sent.push(error), target);
  const fire = (type: string, fields: object) => target.dispatchEvent(Object.assign(new Event(type), fields));
  return { sent, fire };
}

test("uncaught errors and unhandled rejections are both reported", () => {
  const { sent, fire } = watch();
  fire("error", { error: new TypeError("x is undefined"), message: "Uncaught" });
  fire("unhandledrejection", { reason: { code: "network_down", params: { detail: "offline" } } });
  fire("unhandledrejection", { reason: undefined });
  assert.deepEqual(
    sent.map((e) => [e.kind, e.message]),
    [
      ["error", "TypeError: x is undefined"],
      ["rejection", '{"code":"network_down","params":{"detail":"offline"}}'],
      ["rejection", "unhandledrejection"],
    ],
  );
  assert.match(sent[0].stack ?? "", /uiErrors\.test/);
});

test("an error without an Error object keeps the browser message", () => {
  const { sent, fire } = watch();
  fire("error", { error: null, message: "Script error." });
  assert.deepEqual(sent, [{ kind: "error", message: "Script error.", stack: null }]);
});

test("a repeated error is sent once and the total is limited", () => {
  const { sent, fire } = watch();
  Array.from({ length: 5 }).forEach(() => fire("error", { error: "same" }));
  assert.equal(sent.length, 1);
  Array.from({ length: 50 }, (_, i) => fire("error", { error: `error ${i}` }));
  assert.equal(sent.length, 20);
});
