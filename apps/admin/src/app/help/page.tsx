import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { HelpForm } from "@/components/help/help-form";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { HelpSettings, LanguageView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("help");
  return { title: t("title") };
}

export default async function HelpSettingsPage() {
  const staff = await requireStaff("/help");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("help");
  if (!can(staff, P.settingsRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const [settings, langs] = await Promise.all([
    apiGet<HelpSettings>("/admin/help"),
    apiGet<LanguageView[]>("/admin/languages"),
  ]);
  if (!settings.ok || !langs.ok) return <LoadFailed />;
  const languages = langs.data.filter((l) => l.enabled);

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <Card>
        <HelpForm
          settings={settings.data}
          languages={languages}
          canManage={can(staff, P.settingsManage)}
        />
      </Card>
    </div>
  );
}
