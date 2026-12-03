import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { LanguageActions } from "@/components/settings/language-actions";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { LanguageView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("languages");
  return { title: t("title") };
}

export default async function LanguagesPage() {
  const staff = await requireStaff("/languages");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("languages");
  if (!can(staff, P.settingsRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<LanguageView[]>("/admin/languages");
  if (!res.ok) return <LoadFailed />;
  const canManage = can(staff, P.settingsManage);

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <ul className="grid gap-4 lg:grid-cols-2">
        {res.data.map((l) => (
          <li key={l.code}>
            <Card className="flex h-full flex-col gap-3">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h2 className="text-lg font-semibold">
                  {l.english_name}{" "}
                  <span lang={l.code} className="text-text-muted font-normal">
                    ({l.native_name})
                  </span>
                </h2>
                <span className="text-text-muted font-mono text-sm" translate="no">
                  {l.code}
                </span>
              </div>
              <p className="flex flex-wrap gap-2 text-sm">
                <span
                  className={
                    l.enabled
                      ? "rounded-ui bg-success-bg text-success px-2 py-0.5"
                      : "rounded-ui bg-surface-muted px-2 py-0.5"
                  }
                >
                  {l.enabled ? t("on") : t("off")}
                </span>
                {l.is_default ? (
                  <span className="rounded-ui bg-surface-muted px-2 py-0.5">{t("default")}</span>
                ) : null}
                <span className="text-text-muted px-1 py-0.5">
                  {t("accounts", { count: l.account_count })}
                </span>
              </p>
              {canManage ? <LanguageActions language={l} /> : null}
            </Card>
          </li>
        ))}
      </ul>
      <p className="text-text-muted text-sm">{t("note")}</p>
    </div>
  );
}
