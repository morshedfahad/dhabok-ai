import "server-only";

import { iconVersion } from "@dhabok/ui/brand";
import { type IconContext, iconLinks } from "@dhabok/ui/brand-icons";
import { getTranslations } from "next-intl/server";

import { getSite } from "./site";

/** What the icon files are drawn from: the branding set in the Admin Portal. */
export async function iconContext(): Promise<IconContext> {
  const site = await getSite();
  const t = await getTranslations("app");
  return {
    icon: site.icon,
    shareImage: site.shareImage,
    siteName: site.name,
    tagline: t("tagline"),
    apiBase: process.env.API_INTERNAL_URL ?? "http://localhost:8110",
  };
}

/** Versioned links to the icon files. */
export async function brandLinks() {
  const site = await getSite();
  return iconLinks(iconVersion(site.icon, site.shareImage, site.name));
}
