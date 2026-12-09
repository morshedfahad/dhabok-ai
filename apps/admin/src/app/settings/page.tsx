import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { EmailForm } from "@/components/settings/email-form";
import { SignUpForm } from "@/components/settings/sign-up-form";
import { SiteForm } from "@/components/settings/site-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { SettingsView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("settings");
  return { title: t("title") };
}

export default async function SettingsPage() {
  const staff = await requireStaff("/settings");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("settings");
  if (!can(staff, P.settingsRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<SettingsView>("/admin/settings");
  if (!res.ok) return <LoadFailed />;
  const canManage = can(staff, P.settingsManage);

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={canManage ? t("intro") : t("readOnly")} />
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("general")}</h2>
        <SiteForm name={res.data.site.name} canManage={canManage} />
      </Card>
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("signUp")}</h2>
        <SignUpForm
          mode={res.data.sign_up.mode}
          emailCode={res.data.sign_up.email_code}
          canManage={canManage}
        />
      </Card>
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("email")}</h2>
        <EmailForm email={res.data.email} canManage={canManage} />
      </Card>
    </div>
  );
}
