import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { ModuleForm } from "@/components/modules/module-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AdminModuleView, LanguageView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("modules");
  return { title: t("title") };
}

export default async function ModulesPage() {
  const staff = await requireStaff("/modules");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("modules");
  if (!can(staff, P.modulesRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const canManage = can(staff, P.modulesManage);
  const [res, langs] = await Promise.all([
    apiGet<AdminModuleView[]>("/admin/modules"),
    canManage && can(staff, P.settingsRead)
      ? apiGet<LanguageView[]>("/admin/languages")
      : Promise.resolve(null),
  ]);
  if (!res.ok) return <LoadFailed />;
  const locale = await getLocale();
  const languages = langs?.ok ? langs.data : [];

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <ul className="flex flex-col gap-4">
        {res.data.map((m) => {
          const name = pickText(m.name, locale);
          return (
            <li key={m.key}>
              <Card className="flex flex-col gap-3">
                <div className="flex flex-wrap items-baseline justify-between gap-2">
                  <h2 className="text-lg font-semibold">{name}</h2>
                  <span className="text-text-muted font-mono text-sm" translate="no">
                    {m.key}
                  </span>
                </div>
                <p className="text-text-muted text-sm">{pickText(m.description, locale)}</p>
                <p className="flex flex-wrap gap-2 text-sm">
                  <span className="rounded-ui bg-surface-muted px-2 py-0.5">
                    {m.shipped ? t("shipped") : t("notShipped")}
                  </span>
                  <span
                    className={
                      m.available
                        ? "rounded-ui bg-success-bg text-success px-2 py-0.5"
                        : "rounded-ui bg-danger-bg text-danger px-2 py-0.5"
                    }
                  >
                    {m.available ? t("on") : t("off")}
                  </span>
                  <span className="text-text-muted px-1 py-0.5">
                    {t("organizations", { count: m.tenant_count })}
                  </span>
                </p>
                {canManage && languages.length > 0 ? (
                  <details className="group">
                    <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                      {t("edit", { name })}
                    </summary>
                    <div className="mt-4">
                      <ModuleForm module={m} languages={languages} />
                    </div>
                  </details>
                ) : null}
              </Card>
            </li>
          );
        })}
      </ul>
      <p className="text-text-muted text-sm">{t("note")}</p>
    </div>
  );
}
