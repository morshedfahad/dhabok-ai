import { getTranslations } from "next-intl/server";

import { SHARE_SIZE, shareImage } from "@dhabok/ui/brand-icons";

import { getSite } from "@/lib/site";

export const size = SHARE_SIZE;
export const contentType = "image/png";
export const alt = "Dhabok AI";

/** The picture shown when someone shares a link to the site. */
export default async function OpenGraphImage() {
  const t = await getTranslations("app");
  return shareImage((await getSite()).name, t("tagline"));
}
