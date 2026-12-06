import { useLocale, useTranslations } from "next-intl";

import { pickText } from "@dhabok/ui/localized";
import type { ToolUsed } from "@/lib/types";

/** "Used: Weather, Orders" under a reply or a step; failed calls are marked. */
export function ToolsUsed({ tools }: { tools?: ToolUsed[] | null | undefined }) {
  const t = useTranslations("tools");
  const locale = useLocale();
  if (!tools || tools.length === 0) return null;
  return (
    <p className="text-text-muted mt-2 text-sm whitespace-normal">
      {t("used")}{" "}
      {tools.map((tool, i) => (
        <span key={tool.key}>
          {i > 0 ? ", " : ""}
          <span className="font-medium">{pickText(tool.name, locale) || tool.key}</span>
          {tool.status === "error" ? <span className="text-danger"> ({t("failed")})</span> : null}
        </span>
      ))}
    </p>
  );
}
