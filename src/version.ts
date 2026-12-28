/**
 * @file version.ts
 * @brief 표기만 다른 같은 버전인지 확인(core의 `version::same_version`과 같은 규칙)
 */

function key(raw: string | null | undefined): string {
  const text = (raw ?? "").trim().replace(/^(?:version|ver|release|rel|tag|v)?[\s._-]*(?=\d)/i, "");
  return /^\d+(\.\d+)*$/.test(text) ? text.replace(/(\.0+)+$/, "") : text.toLowerCase();
}

/** `v2.0`과 `2.0`처럼 표기만 다른 같은 버전인지. 버전으로 읽을 수 없는 값은 글자가 같을 때만 같다. */
export function sameVersion(a: string | null | undefined, b: string | null | undefined): boolean {
  return key(a) === key(b);
}
