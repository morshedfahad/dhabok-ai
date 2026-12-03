import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import { isKnownTemplate } from "@/lib/templates";
import type { TemplateSummary } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("templates");
  return { title: t("title") };
}

export default async function TemplatesPage() {
  const staff = await requireStaff("/email-templates");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("templates");
  const format = await getFormatter();
  if (!can(staff, P.settingsRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<TemplateSummary[]>("/admin/email-templates");
  if (!res.ok) return <LoadFailed />;
  const keys = [...new Set(res.data.map((r) => r.key))];

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <ul className="grid gap-4 lg:grid-cols-2">
        {keys.map((key) => (
          <li key={key}>
            <Card className="flex h-full flex-col gap-3">
              <h2 className="text-lg font-semibold">
                {isKnownTemplate(key) ? t(`names.${key}`) : key}
              </h2>
              <ul className="flex flex-col gap-2">
                {res.data
                  .filter((r) => r.key === key)
                  .map((r) => (
                    <li key={r.locale}>
                      <Link
                        href={`/email-templates/${encodeURIComponent(key)}/${encodeURIComponent(r.locale)}`}
                        className="rounded-ui border-border hover:bg-surface-muted flex flex-col gap-1 border p-3"
                      >
                        <span className="flex flex-wrap items-center gap-2 text-sm">
                          <span className="font-medium">{t("language", { locale: r.locale })}</span>
                          <span className="text-text-muted">
                            {t("versionInfo", {
                              version: r.version,
                              date: format.dateTime(new Date(r.published_at), {
                                dateStyle: "medium",
                              }),
                            })}
                          </span>
                        </span>
                        <span className="text-text-muted text-sm break-words">{r.subject}</span>
                      </Link>
                    </li>
                  ))}
              </ul>
            </Card>
          </li>
        ))}
      </ul>
    </div>
  );
}
