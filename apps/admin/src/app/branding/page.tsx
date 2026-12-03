import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { BrandColorsForm } from "@/components/settings/brand-colors-form";
import { LogoField } from "@/components/settings/logo-field";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { BrandingView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("branding");
  return { title: t("title") };
}

export default async function BrandingPage() {
  const staff = await requireStaff("/branding");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("branding");
  if (!can(staff, P.settingsRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<BrandingView>("/admin/branding");
  if (!res.ok) return <LoadFailed />;
  const canManage = can(staff, P.settingsManage);
  const b = res.data;

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("logo")}</h2>
        <p className="text-text-muted text-sm">{t("logoIntro")}</p>
        <div className="grid gap-6 lg:grid-cols-2">
          <LogoField
            variant="light"
            url={b.logo_light}
            maxBytes={b.logo_max_bytes}
            canManage={canManage}
          />
          <LogoField
            variant="dark"
            url={b.logo_dark}
            maxBytes={b.logo_max_bytes}
            canManage={canManage}
          />
        </div>
      </Card>
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("colors")}</h2>
        <p className="text-text-muted text-sm">{t("colorsIntro")}</p>
        <BrandColorsForm light={b.primary_light} dark={b.primary_dark} canManage={canManage} />
      </Card>
    </div>
  );
}
