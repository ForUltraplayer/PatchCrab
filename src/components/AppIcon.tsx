/**
 * @file AppIcon.tsx
 * @brief 실제 프로그램 아이콘(data URI) 또는 첫 글자 모노그램 표시
 */
import { useState } from "react";

interface AppIconProps {
  name: string;
  dataUri?: string | null;
  size?: number;
}

export function AppIcon({ name, dataUri, size = 22 }: AppIconProps) {
  const [failedUri, setFailedUri] = useState<string | null>(null);
  const first = name.trim().charAt(0).toUpperCase() || "?";
  const radius = size >= 32 ? 8 : 5;

  if (dataUri && failedUri !== dataUri) {
    return (
      <img
        src={dataUri}
        alt=""
        width={size}
        height={size}
        onError={() => setFailedUri(dataUri)}
        className="shrink-0 object-contain"
        style={{ width: size, height: size, borderRadius: radius }}
      />
    );
  }

  return (
    <span
      aria-hidden="true"
      className="inline-flex shrink-0 items-center justify-center font-semibold select-none"
      style={{
        width: size,
        height: size,
        borderRadius: radius,
        fontSize: size >= 32 ? 15 : 12,
        backgroundColor: "light-dark(#e7e4dd, #2a3036)",
        color: "light-dark(#403d37, #d6d3cb)",
      }}
    >
      {first}
    </span>
  );
}
