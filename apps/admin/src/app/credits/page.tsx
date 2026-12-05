import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { CreditSettingsForm } from "@/components/credits/credit-settings-form";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { CreditSettings } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("credits");
  return { title: t("title") };
}

export default async function CreditsPage() {
  const staff = await requireStaff("/credits");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("credits");
  if (!can(staff, P.billingRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<CreditSettings>("/admin/billing/credits");
  if (!res.ok) return <LoadFailed />;
  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <Card className="flex max-w-2xl flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("settings")}</h2>
        <CreditSettingsForm settings={res.data} canManage={can(staff, P.billingManage)} />
      </Card>
    </div>
  );
}
