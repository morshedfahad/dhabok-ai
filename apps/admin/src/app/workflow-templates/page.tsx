import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { WorkflowTemplateForm } from "@/components/workflows/workflow-template-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AgentTemplateView, LanguageView, WorkflowTemplateView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("workflowTemplates");
  return { title: t("title") };
}

export default async function WorkflowTemplatesPage() {
  const staff = await requireStaff("/workflow-templates");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("workflowTemplates");
  if (!can(staff, P.aiRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const canManage = can(staff, P.aiManage) && can(staff, P.settingsRead);
  const [templates, agentTemplates, langs] = await Promise.all([
    apiGet<WorkflowTemplateView[]>("/admin/workflows/templates"),
    apiGet<AgentTemplateView[]>("/admin/ai/agent-templates"),
    canManage ? apiGet<LanguageView[]>("/admin/languages") : Promise.resolve(null),
  ]);
  if (!templates.ok || !agentTemplates.ok) return <LoadFailed />;
  const locale = await getLocale();
  const languages = langs?.ok ? langs.data : [];
  const editable = canManage && languages.length > 0;
  const agentName = (id?: string | null) => {
    const a = agentTemplates.data.find((x) => x.id === id);
    return a ? pickText(a.name, locale) : null;
  };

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
                  <p className="text-sm">{t("stepCount", { count: tpl.steps.length })}</p>
                  <details>
                    <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                      {editable ? t("edit", { name }) : t("showSteps")}
                    </summary>
                    <div className="mt-4">
                      {editable ? (
                        <WorkflowTemplateForm
                          template={tpl}
                          languages={languages}
                          agentTemplates={agentTemplates.data}
                        />
                      ) : (
                        <ol className="flex flex-col gap-2 text-sm">
                          {tpl.steps.map((s, i) => (
                            <li key={i} className="bg-surface-muted rounded-ui p-3">
                              <p className="font-medium">
                                {t("step", { n: i + 1 })}
                                {agentName(s.agent_template_id)
                                  ? ` · ${agentName(s.agent_template_id)}`
                                  : ""}
                              </p>
                              <p className="break-words whitespace-pre-wrap">{s.instruction}</p>
                            </li>
                          ))}
                        </ol>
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
            <WorkflowTemplateForm languages={languages} agentTemplates={agentTemplates.data} />
          </Card>
        </details>
      ) : null}
    </div>
  );
}
