/** Text per language code, as the API stores names and descriptions. */
export type Localized = Record<string, string>;

/**
 * The text for `locale`, falling back to the site's default language, then
 * to English, then to whatever there is.
 */
export function pickText(
  text: Localized | null | undefined,
  locale: string,
  fallback = "en",
): string {
  if (!text) return "";
  return text[locale] ?? text[fallback] ?? text.en ?? Object.values(text)[0] ?? "";
}
