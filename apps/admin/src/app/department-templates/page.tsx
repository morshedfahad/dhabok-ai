import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { DepartmentTemplateForm } from "@/components/department-templates/template-form";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { CapabilityView, DepartmentTemplateView, LanguageView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("departmentTemplates");
  return { title: t("title") };
}

export default async function DepartmentTemplatesPage() {
  const staff = await requireStaff("/department-templates");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("departmentTemplates");
  if (!can(staff, P.aiRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const canManage = can(staff, P.aiManage);
  const [templates, capabilities, langs] = await Promise.all([
    apiGet<DepartmentTemplateView[]>("/admin/department-templates"),
    apiGet<CapabilityView[]>("/admin/capabilities"),
    canManage && can(staff, P.settingsRead)
      ? apiGet<LanguageView[]>("/admin/languages")
      : Promise.resolve(null),
  ]);
  if (!templates.ok || !capabilities.ok) return <LoadFailed />;
  const locale = await getLocale();
  const languages = langs?.ok ? langs.data : [];
  const editable = canManage && languages.length > 0;
  const capName = new Map(capabilities.data.map((c) => [c.key, pickText(c.name, locale)]));

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      {templates.data.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <ul className="flex flex-col gap-4">
          {templates.data.map((tpl) => {
            const name = pickText(tpl.name, locale);
            const description = pickText(tpl.description, locale);
            const archived = tpl.status === "archived";
            return (
              <li key={tpl.id}>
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
                  {description ? <p className="text-text-muted text-sm">{description}</p> : null}
                  <p className="text-sm">
                    {t("usage", { count: tpl.department_count })} ·{" "}
                    {t("version", { version: tpl.version })}
                  </p>
                  {tpl.roles.length > 0 ? (
                    <ul className="flex flex-col gap-1 text-sm">
                      {tpl.roles.map((r, i) => (
                        <li key={r.name} className="break-words">
                          <span className="font-medium">{r.name}</span>
                          {r.role ? ` · ${r.role}` : ""}
                          {i === 0 ? ` · ${t("leads")}` : ""}
                          {r.capability_keys.length > 0
                            ? ` · ${r.capability_keys.map((k) => capName.get(k) ?? k).join(", ")}`
                            : ""}
                        </li>
                      ))}
                    </ul>
                  ) : null}
                  {editable ? (
                    <details>
                      <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                        {t("edit", { name })}
                      </summary>
                      <div className="mt-4">
                        <DepartmentTemplateForm
                          template={tpl}
                          languages={languages}
                          capabilities={capabilities.data}
                        />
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
        <details open={templates.data.length === 0}>
          <summary className="text-primary w-fit cursor-pointer font-medium underline-offset-4 hover:underline">
            {t("addTitle")}
          </summary>
          <Card className="mt-4 flex flex-col gap-4">
            <DepartmentTemplateForm languages={languages} capabilities={capabilities.data} />
          </Card>
        </details>
      ) : null}
    </div>
  );
}
