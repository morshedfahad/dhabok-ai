import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { CapabilityForm } from "@/components/capabilities/capability-form";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { CapabilityView, LanguageView, ToolView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("capabilities");
  return { title: t("title") };
}

export default async function CapabilitiesPage() {
  const staff = await requireStaff("/capabilities");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("capabilities");
  if (!can(staff, P.aiRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const canManage = can(staff, P.aiManage);
  const [capabilities, tools, langs] = await Promise.all([
    apiGet<CapabilityView[]>("/admin/capabilities"),
    apiGet<ToolView[]>("/admin/tools"),
    canManage && can(staff, P.settingsRead)
      ? apiGet<LanguageView[]>("/admin/languages")
      : Promise.resolve(null),
  ]);
  if (!capabilities.ok || !tools.ok) return <LoadFailed />;
  const locale = await getLocale();
  const languages = langs?.ok ? langs.data : [];
  const editable = canManage && languages.length > 0;
  const toolName = new Map(tools.data.map((tool) => [tool.id, pickText(tool.name, locale)]));

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      {capabilities.data.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <ul className="flex flex-col gap-4">
          {capabilities.data.map((cap) => {
            const name = pickText(cap.name, locale);
            const description = pickText(cap.description, locale);
            const archived = cap.status === "archived";
            return (
              <li key={cap.id}>
                <Card className="flex flex-col gap-3">
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <h2 className="text-lg font-semibold break-words">{name}</h2>
                    <span
                      className={`rounded-ui px-2 py-0.5 text-sm ${
                        archived ? "bg-surface-muted" : "bg-success-bg text-success"
                      }`}
                    >
                      {archived ? t("archived") : t("active")}
                    </span>
                  </div>
                  <p className="font-mono text-sm break-all" dir="ltr">
                    {cap.key}
                  </p>
                  {description ? <p className="text-text-muted text-sm">{description}</p> : null}
                  <p className="text-sm">
                    {t("agentCount", { count: cap.agent_count })}
                    {cap.requires_approval ? ` · ${t("approvalBadge")}` : ""}
                  </p>
                  {cap.tool_ids.length > 0 ? (
                    <p className="text-sm">
                      {t("toolList", {
                        tools: cap.tool_ids.map((id) => toolName.get(id) ?? id).join(", "),
                      })}
                    </p>
                  ) : null}
                  {editable ? (
                    <details>
                      <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                        {t("edit", { name })}
                      </summary>
                      <div className="mt-4">
                        <CapabilityForm capability={cap} languages={languages} tools={tools.data} />
                      </div>
                    </details>
                  ) : null}
                </Card>
              </li>
            );
          })}
        </ul>
      )}
      {editable ? (
        <details open={capabilities.data.length === 0}>
          <summary className="text-primary w-fit cursor-pointer font-medium underline-offset-4 hover:underline">
            {t("addTitle")}
          </summary>
          <Card className="mt-4 flex flex-col gap-4">
            <CapabilityForm languages={languages} tools={tools.data} />
          </Card>
        </details>
      ) : null}
    </div>
  );
}
