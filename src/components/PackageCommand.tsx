/**
 * @file PackageCommand.tsx
 * @brief npm · uv 도구의 업데이트 명령 표시와 복사
 */
import { t } from "../i18n.ts";
import type { PackageInfo } from "../types.ts";
import { CopyCommand } from "./CopyCommand.tsx";

export function PackageCommand({ pkg }: { pkg: PackageInfo }) {
  if (!pkg.update_command) {
    return pkg.command_unavailable ? (
      <p className="m-0 mt-4" style={{ fontSize: 13, color: "var(--a-ink-muted)" }}>
        {t(`command.unavailable.${pkg.command_unavailable}`)}
      </p>
    ) : null;
  }
  return (
    <section
      aria-label={t("command.title")}
      className="mt-4 rounded-md px-3.5 py-3"
      style={{
        backgroundColor: "var(--a-surface)",
        border: "1px solid var(--a-border)",
        fontSize: 13,
      }}
    >
      <h3 className="m-0 font-semibold" style={{ fontSize: 13 }}>
        {t("command.title")}
      </h3>
      <p className="m-0 mt-1" style={{ color: "var(--a-ink-muted)" }}>
        {t("command.hint")}
      </p>
      <CopyCommand command={pkg.update_command} />
    </section>
  );
}
