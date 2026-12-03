import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { TemplateEditor } from "@/components/settings/template-editor";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import { isKnownTemplate, TEMPLATE_PART } from "@/lib/templates";
import type { TemplateDetail } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("templates");
  return { title: t("title") };
}

export default async function TemplatePage({
  params,
}: {
  params: Promise<{ key: string; locale: string }>;
}) {
  const { key, locale } = await params;
  if (!TEMPLATE_PART.test(key) || !TEMPLATE_PART.test(locale)) notFound();
  const staff = await requireStaff(`/email-templates/${key}/${locale}`);
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("templates");
  if (!can(staff, P.settingsRead)) return <NoPermission />;

  const res = await apiGet<TemplateDetail>(`/admin/email-templates/${key}/${locale}`);
  if (!res.ok && res.error.status === 404) notFound();
  if (!res.ok) return <LoadFailed />;
  const name = isKnownTemplate(key) ? t(`names.${key}`) : key;

  return (
    <div className="flex flex-col gap-6">
      <Link
        href="/email-templates"
        className="text-primary text-sm underline-offset-4 hover:underline"
      >
        ← {t("back")}
      </Link>
      <PageHeader title={name} intro={t("language", { locale })} />
      <Card>
        <TemplateEditor template={res.data} canManage={can(staff, P.settingsManage)} />
      </Card>
    </div>
  );
}
