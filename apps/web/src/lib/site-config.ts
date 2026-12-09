import {
  type Brand,
  DEFAULT_ICON,
  DEFAULT_SURFACES,
  type IconBrand,
  type Logos,
  parseBrand,
  parseIcon,
  parseLogos,
  parseShareImage,
  parseSurfaces,
  type Surfaces,
} from "@dhabok/ui/brand";

import { defaultLocale, type Locale, locales } from "@/i18n/config";

/** What the site shows, as set in the Admin Portal. */
export interface SiteConfig {
  name: string;
  /** Languages people can choose here: turned on by staff and shipped with this app. */
  languages: { code: Locale; nativeName: string }[];
  defaultLanguage: Locale;
  signUp: "open" | "invite_only";
  /** Brand colours chosen in the Admin Portal; null keeps the built-in ones. */
  brand: Brand;
  logos: Logos;
  /** Page and card backgrounds of each theme. */
  surfaces: Surfaces;
  /** App icon colours and the uploaded icon, if any. */
  icon: IconBrand;
  /** The uploaded share image, if any. */
  shareImage: string | null;
  /** People may sign in with Google (switched on in the Admin Portal). */
  googleSignIn: boolean;
  /** People may sign in with a code sent by email. */
  emailCode: boolean;
}

const shippedNames: Record<Locale, string> = { en: "English", "bn-BD": "বাংলা" };

/** Used when the API can't be reached. */
export const fallbackSite: SiteConfig = {
  name: "Dhabok AI",
  languages: locales.map((code) => ({ code, nativeName: shippedNames[code] })),
  defaultLanguage: defaultLocale,
  signUp: "open",
  brand: { light: null, dark: null },
  logos: { light: null, dark: null },
  surfaces: DEFAULT_SURFACES,
  icon: DEFAULT_ICON,
  shareImage: null,
  googleSignIn: false,
  emailCode: false,
};

const isLocale = (value: unknown): value is Locale =>
  typeof value === "string" && (locales as readonly string[]).includes(value);

/**
 * Reads `GET /api/v1/site`, keeping only languages this app has translations
 * for. Anything malformed falls back to the defaults, field by field.
 */
export function parseSite(body: unknown): SiteConfig {
  const b = (typeof body === "object" && body !== null ? body : {}) as Record<string, unknown>;
  const languages = Array.isArray(b.languages)
    ? b.languages.flatMap((l: unknown) => {
        const { code, native_name } = (l ?? {}) as Record<string, unknown>;
        return isLocale(code)
          ? [{ code, nativeName: typeof native_name === "string" ? native_name : code }]
          : [];
      })
    : [];
  const usable = languages.length > 0 ? languages : fallbackSite.languages;
  const defaultLanguage =
    isLocale(b.default_language) && usable.some((l) => l.code === b.default_language)
      ? b.default_language
      : (usable[0]?.code ?? defaultLocale);
  const name = typeof b.name === "string" && b.name.trim() ? b.name.trim() : fallbackSite.name;
  return {
    name,
    languages: usable,
    defaultLanguage,
    signUp: b.sign_up === "invite_only" ? "invite_only" : "open",
    brand: parseBrand(b.brand),
    logos: parseLogos(b.logo),
    surfaces: parseSurfaces(b.surfaces),
    icon: parseIcon(b.icon),
    shareImage: parseShareImage(b.share_image),
    googleSignIn: b.google_sign_in === true,
    emailCode: b.email_code === true,
  };
}

/** The visitor's language: their choice if it is offered, else the site default. */
export function siteLocale(site: SiteConfig, chosen: string | undefined): Locale {
  return site.languages.find((l) => l.code === chosen)?.code ?? site.defaultLanguage;
}

/** The invitation token inside a `next` path like `/invitations/accept?token=…`. */
export function invitationToken(next: string): string | null {
  if (!next.startsWith("/invitations/accept?")) return null;
  const token = new URLSearchParams(next.slice(next.indexOf("?") + 1)).get("token");
  return token && token.length <= 200 ? token : null;
}
