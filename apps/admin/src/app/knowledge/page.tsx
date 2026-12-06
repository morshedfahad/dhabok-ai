import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { KnowledgeSettingsForm } from "@/components/knowledge/knowledge-settings-form";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { KnowledgeSettings } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("knowledge");
  return { title: t("title") };
}

export default async function KnowledgePage() {
  const staff = await requireStaff("/knowledge");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("knowledge");
  if (!can(staff, P.settingsRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<KnowledgeSettings>("/admin/knowledge/settings");
  if (!res.ok) return <LoadFailed />;
  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <Card className="flex max-w-2xl flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("settings")}</h2>
        <KnowledgeSettingsForm settings={res.data} canManage={can(staff, P.settingsManage)} />
      </Card>
    </div>
  );
}
