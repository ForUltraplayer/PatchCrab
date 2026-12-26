/**
 * @file NumberField.tsx
 * @brief 설정의 숫자 입력 칸. 입력하는 동안에는 쓴 글자를 그대로 두고, 칸을 벗어날 때 범위에 맞춘다.
 */
import { numberIn, type NumberLimits } from "../numberIn.ts";

interface NumberFieldProps {
  id: string;
  label: string;
  unit: string;
  limits: NumberLimits;
  /** 입력한 글자. 저장할 때 `numberIn`으로 바꾼다. */
  text: string;
  onText: (text: string) => void;
}

export function NumberField({ id, label, unit, limits, text, onText }: NumberFieldProps) {
  return (
    <div className="flex items-center justify-between gap-4">
      <label htmlFor={id} className="font-medium">
        {label}
      </label>
      <div className="ak-number">
        <input
          id={id}
          type="number"
          min={limits.min}
          max={limits.max}
          value={text}
          onChange={(e) => onText(e.target.value)}
          onBlur={() => {
            const fitted = String(numberIn(text, limits));
            if (fitted !== text) onText(fitted);
          }}
          className="tabular-nums h-8 w-full rounded-md px-2 text-right"
          style={{ backgroundColor: "var(--a-bg)", border: "1px solid var(--a-border-strong)", color: "var(--a-ink)" }}
        />
        <span style={{ color: "var(--a-ink-muted)" }}>{unit}</span>
      </div>
    </div>
  );
}
