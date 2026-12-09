import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { BrandColorsForm } from "@/components/settings/brand-colors-form";
import { IconFiles } from "@/components/settings/icon-files";
import { LogoField } from "@/components/settings/logo-field";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import { iconFileVersion } from "@/lib/site-brand";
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
        <BrandColorsForm colors={b.colors} builtIn={b.built_in} canManage={canManage} />
      </Card>
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("images")}</h2>
        <p className="text-text-muted text-sm">{t("imagesIntro")}</p>
        <div className="grid gap-6 lg:grid-cols-2">
          <LogoField
            variant="icon"
            url={b.app_icon}
            maxBytes={b.logo_max_bytes}
            canManage={canManage}
            icon={{
              tile: b.colors.icon_tile ?? b.built_in.icon_tile,
              accent: b.colors.icon_accent ?? b.built_in.icon_accent,
            }}
          />
          <LogoField
            variant="share"
            url={b.share_image}
            maxBytes={b.share_max_bytes}
            canManage={canManage}
          />
        </div>
      </Card>
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("files")}</h2>
        <p className="text-text-muted text-sm">{t("filesIntro")}</p>
        <IconFiles
          siteUrl={process.env.DHABOK_PUBLIC_URL ?? ""}
          version={await iconFileVersion()}
        />
      </Card>
    </div>
  );
}
