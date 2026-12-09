import type { MetadataRoute } from "next";
import { getTranslations } from "next-intl/server";

import { MARK_COLORS } from "@dhabok/ui/logo-mark";

import { getSite } from "@/lib/site";

/** Lets phones add the site to the home screen with the Dhabok icon. */
export default async function manifest(): Promise<MetadataRoute.Manifest> {
  const t = await getTranslations("app");
  const name = (await getSite()).name;
  return {
    name,
    short_name: name,
    description: t("tagline"),
    start_url: "/",
    display: "standalone",
    background_color: "#ffffff",
    theme_color: MARK_COLORS.tile,
    icons: [
      { src: "/brand-icon/icon-192.png", sizes: "192x192", type: "image/png", purpose: "any" },
      { src: "/brand-icon/icon-512.png", sizes: "512x512", type: "image/png", purpose: "any" },
      {
        src: "/brand-icon/maskable-512.png",
        sizes: "512x512",
        type: "image/png",
        purpose: "maskable",
      },
    ],
  };
}
