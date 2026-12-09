import type { MetadataRoute } from "next";
import { getTranslations } from "next-intl/server";

import { brandLinks } from "@/lib/brand-assets";
import { getSite } from "@/lib/site";

/** Lets phones add the site to the home screen with the app icon set in Branding. */
export default async function manifest(): Promise<MetadataRoute.Manifest> {
  const t = await getTranslations("app");
  const site = await getSite();
  const name = site.name;
  return {
    name,
    short_name: name,
    description: t("tagline"),
    start_url: "/",
    display: "standalone",
    background_color: site.surfaces.light.background,
    theme_color: site.icon.tile,
    icons: (await brandLinks()).manifest,
  };
}
