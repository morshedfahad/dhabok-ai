import { cookies } from "next/headers";
import { getRequestConfig } from "next-intl/server";

import { getSite } from "@/lib/site";
import { siteLocale } from "@/lib/site-config";

import { LOCALE_COOKIE } from "./config";

export default getRequestConfig(async () => {
  const store = await cookies();
  // The visitor's language if staff have it turned on, else the site default.
  const locale = siteLocale(await getSite(), store.get(LOCALE_COOKIE)?.value);
  const messages = (await import(`../../messages/${locale}.json`)).default;
  return { locale, messages, timeZone: "Asia/Dhaka" };
});
