/** Supported locales. English and Bangla from the first release. */
export const locales = ["en", "bn-BD"] as const;
export type Locale = (typeof locales)[number];
export const defaultLocale: Locale = "en";

/** Cookie names for per-browser display preferences. */
export const LOCALE_COOKIE = "dhabok_locale";
export const THEME_COOKIE = "dhabok_theme";
export const SIDEBAR_COOKIE = "dhabok_sidebar";

export const themes = ["system", "light", "dark"] as const;
export type Theme = (typeof themes)[number];

export const sidebarStates = ["expanded", "collapsed"] as const;
export type SidebarState = (typeof sidebarStates)[number];

function pick<T extends string>(allowed: readonly T[], value: string | undefined, fallback: T): T {
  return allowed.includes(value as T) ? (value as T) : fallback;
}

/** Accepts only known values, so a tampered cookie can't inject anything. */
export const resolveLocale = (value?: string): Locale => pick(locales, value, defaultLocale);
export const resolveTheme = (value?: string): Theme => pick(themes, value, "system");
export const resolveSidebar = (value?: string): SidebarState =>
  pick(sidebarStates, value, "expanded");
