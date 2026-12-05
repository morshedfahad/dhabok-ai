import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { TemplateForm } from "@/components/agents/template-form";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AgentTemplateView, LanguageView, ModelView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("agentTemplates");
  return { title: t("title") };
}

export default async function AgentTemplatesPage() {
  const staff = await requireStaff("/agent-templates");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("agentTemplates");
  if (!can(staff, P.aiRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const canManage = can(staff, P.aiManage) && can(staff, P.settingsRead);
  const [templates, models, langs] = await Promise.all([
    apiGet<AgentTemplateView[]>("/admin/ai/agent-templates"),
    apiGet<ModelView[]>("/admin/ai/models"),
    canManage ? apiGet<LanguageView[]>("/admin/languages") : Promise.resolve(null),
  ]);
  if (!templates.ok || !models.ok) return <LoadFailed />;
  const locale = await getLocale();
  const languages = langs?.ok ? langs.data : [];
  const editable = canManage && languages.length > 0;

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      {templates.data.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <ul className="flex flex-col gap-4">
          {templates.data.map((tpl) => {
            const name = pickText(tpl.name, locale);
            return (
              <li key={tpl.id}>
                <Card className="flex flex-col gap-3">
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <h2 className="text-lg font-semibold break-words">{name}</h2>
                    <span
                      className={`rounded-ui px-2 py-0.5 text-sm ${
                        tpl.published ? "bg-success-bg text-success" : "bg-surface-muted"
                      }`}
                    >
                      {tpl.published ? t("publishedBadge") : t("draftBadge")}
                    </span>
                  </div>
                  {pickText(tpl.description, locale) ? (
                    <p className="text-text-muted text-sm">{pickText(tpl.description, locale)}</p>
                  ) : null}
                  <dl className="grid gap-x-4 gap-y-1 text-sm sm:grid-cols-[max-content_1fr]">
                    <dt className="text-text-muted">{t("model")}</dt>
                    <dd>{tpl.model_id ? (tpl.model_name ?? "") : t("defaultModelNone")}</dd>
                    <dt className="text-text-muted">{t("usedBy")}</dt>
                    <dd>{t("agentCount", { count: tpl.agent_count })}</dd>
                  </dl>
                  <details>
                    <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                      {editable ? t("edit", { name }) : t("showInstructions")}
                    </summary>
                    <div className="mt-4">
                      {editable ? (
                        <TemplateForm template={tpl} languages={languages} models={models.data} />
                      ) : (
                        <p className="bg-surface-muted rounded-ui p-3 text-sm break-words whitespace-pre-wrap">
                          {tpl.instructions}
                        </p>
                      )}
                    </div>
                  </details>
                </Card>
              </li>
            );
          })}
        </ul>
      )}
      {editable ? (
        <details open={templates.data.length === 0}>
          <summary className="text-primary w-fit cursor-pointer font-medium underline-offset-4 hover:underline">
            {t("addTitle")}
          </summary>
          <Card className="mt-4 flex flex-col gap-4">
            <p className="text-text-muted text-sm">{t("addIntro")}</p>
            <TemplateForm languages={languages} models={models.data} />
          </Card>
        </details>
      ) : null}
    </div>
  );
}
