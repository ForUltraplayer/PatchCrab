/**
 * @file numberIn.ts
 * @brief 숫자 입력 칸의 글자를 저장할 값으로 바꾼다.
 */

export interface NumberLimits {
  min: number;
  max: number;
  /** 비워 두면 쓸 값 */
  saved: number;
}

/** 입력한 글자를 저장할 수 있는 정수로 바꾼다. */
export function numberIn(text: string, { min, max, saved }: NumberLimits): number {
  const value = text.trim() === "" ? Number.NaN : Math.trunc(Number(text));
  return Number.isNaN(value) ? saved : Math.min(max, Math.max(min, value));
}
