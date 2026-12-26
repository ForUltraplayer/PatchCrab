/**
 * @file numberIn.test.ts
 * @brief 설정에 입력한 숫자를 저장할 값으로 바꾸는 시험(`npm test`)
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import { numberIn } from "./numberIn.ts";

test("typed numbers are fitted to the limits, and an empty field keeps the saved value", () => {
  const megabytes = { min: 64, max: 51200, saved: 1024 };
  const cases: [string, number][] = [
    ["512", 512],
    ["5", 64],
    ["99999", 51200],
    ["-3", 64],
    ["70.9", 70],
    ["", 1024],
    [" ", 1024],
    ["abc", 1024],
  ];
  assert.deepEqual(cases.map(([text]) => numberIn(text, megabytes)), cases.map(([, value]) => value));
  assert.equal(numberIn("0", { min: 0, max: 90, saved: 3 }), 0);
});
