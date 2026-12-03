/** Supported locales: the same as the customer site. */
export const locales = ["en", "bn-BD"] as const;
export type Locale = (typeof locales)[number];
export const defaultLocale: Locale = "en";

/**
 * Cookie names for display preferences. The admin site has its own host, so
 * these never mix with the customer site's cookies of the same name.
 */
export const LOCALE_COOKIE = "dhabok_locale";
export const THEME_COOKIE = "dhabok_theme";

export const themes = ["system", "light", "dark"] as const;
export type Theme = (typeof themes)[number];

function pick<T extends string>(allowed: readonly T[], value: string | undefined, fallback: T): T {
  return allowed.includes(value as T) ? (value as T) : fallback;
}

/** Accepts only known values, so a tampered cookie can't inject anything. */
export const resolveLocale = (value?: string): Locale => pick(locales, value, defaultLocale);
export const resolveTheme = (value?: string): Theme => pick(themes, value, "system");
