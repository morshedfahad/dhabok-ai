import "server-only";

import { cookies } from "next/headers";

import {
  LOCALE_COOKIE,
  SIDEBAR_COOKIE,
  THEME_COOKIE,
  resolveLocale,
  resolveSidebar,
  resolveTheme,
  type Locale,
  type SidebarState,
  type Theme,
} from "@/i18n/config";

export interface Preferences {
  locale: Locale;
  theme: Theme;
  sidebar: SidebarState;
}

/** Reads display preferences from cookies, ignoring unknown values. */
export async function getPreferences(): Promise<Preferences> {
  const store = await cookies();
  return {
    locale: resolveLocale(store.get(LOCALE_COOKIE)?.value),
    theme: resolveTheme(store.get(THEME_COOKIE)?.value),
    sidebar: resolveSidebar(store.get(SIDEBAR_COOKIE)?.value),
  };
}
