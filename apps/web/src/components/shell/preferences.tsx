import { getTranslations } from "next-intl/server";

import { Button } from "@dhabok/ui/button";
import type { Locale, Theme } from "@/i18n/config";
import { setLocale, setTheme } from "@/lib/actions";
import { getSite } from "@/lib/site";

/**
 * Theme and language controls. Plain forms with server actions, so they work
 * before JavaScript loads. The current choice is marked with aria-pressed.
 */
export async function Preferences({ theme, locale }: { theme: Theme; locale: Locale }) {
  const t = await getTranslations("preferences");
  const site = await getSite();
  const themeOptions: { value: Theme; label: string }[] = [
    { value: "system", label: t("themeSystem") },
    { value: "light", label: t("themeLight") },
    { value: "dark", label: t("themeDark") },
  ];
  // Only the languages staff have turned on; each named in its own language.
  const localeOptions: { value: Locale; label: string; lang: string }[] = site.languages.map(
    (l) => ({ value: l.code, label: l.nativeName, lang: l.code.split("-")[0] ?? l.code }),
  );

  return (
    <div className="flex flex-col gap-4">
      <form action={setTheme}>
        <fieldset>
          <legend className="text-text-muted mb-2 text-sm font-medium">{t("theme")}</legend>
          <div className="flex flex-wrap gap-2">
            {themeOptions.map((o) => (
              <Button
                key={o.value}
                type="submit"
                name="theme"
                value={o.value}
                size="sm"
                variant={theme === o.value ? "selected" : "outline"}
                aria-pressed={theme === o.value}
              >
                {o.label}
              </Button>
            ))}
          </div>
        </fieldset>
      </form>
      {localeOptions.length < 2 ? null : (
        <form action={setLocale}>
          <fieldset>
            <legend className="text-text-muted mb-2 text-sm font-medium">{t("language")}</legend>
            <div className="flex flex-wrap gap-2">
              {localeOptions.map((o) => (
                <Button
                  key={o.value}
                  type="submit"
                  name="locale"
                  value={o.value}
                  lang={o.lang}
                  size="sm"
                  variant={locale === o.value ? "selected" : "outline"}
                  aria-pressed={locale === o.value}
                >
                  {o.label}
                </Button>
              ))}
            </div>
          </fieldset>
        </form>
      )}
    </div>
  );
}
