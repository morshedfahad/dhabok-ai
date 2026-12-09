/**
 * Branding from `GET /api/v1/site`: brand colours, backgrounds, icon colours
 * and image addresses, all managed in the Admin Portal. The API checks
 * colours for contrast before saving; this file checks the shape again,
 * because the colours go into a <style> element.
 */

export interface BrandColor {
  primary: string;
  primaryFg: string;
}

export interface Brand {
  light: BrandColor | null;
  dark: BrandColor | null;
}

export interface Logos {
  light: string | null;
  dark: string | null;
}

/** Page and card background of one theme. */
export interface Surface {
  background: string;
  card: string;
}

export interface Surfaces {
  light: Surface;
  dark: Surface;
}

/** App icon: tile colours, accent, and an uploaded image if any. */
export interface IconBrand {
  tile: string;
  tileDark: string;
  accent: string;
  image: string | null;
}

/** Built-in backgrounds (theme.css); matches the API. */
export const DEFAULT_SURFACES: Surfaces = {
  light: { background: "#fdfcf3", card: "#ffffff" },
  dark: { background: "#0e1b26", card: "#142636" },
};

/** Built-in icon colours (logo-mark.tsx); matches the API. */
export const DEFAULT_ICON: IconBrand = {
  tile: "#234e70",
  tileDark: "#3a73a0",
  accent: "#fbf8be",
  image: null,
};

const HEX = /^#[0-9a-f]{6}$/;
const ASSET = /^\/api\/v1\/site\/logo\/(light|dark|icon|share)\?v=[0-9a-f]{1,64}$/;
const LOGO = /^\/api\/v1\/site\/logo\/(light|dark)\?v=[0-9a-f]{1,64}$/;

const hex = (value: unknown, fallback: string): string =>
  typeof value === "string" && HEX.test(value) ? value : fallback;
const asset = (value: unknown, kind: string): string | null =>
  typeof value === "string" && ASSET.test(value) && value.includes(`/logo/${kind}?`) ? value : null;

function record(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null ? (value as Record<string, unknown>) : {};
}

function color(value: unknown): BrandColor | null {
  const { primary, primary_fg } = record(value);
  return typeof primary === "string" &&
    HEX.test(primary) &&
    typeof primary_fg === "string" &&
    HEX.test(primary_fg)
    ? { primary, primaryFg: primary_fg }
    : null;
}

export function parseBrand(value: unknown): Brand {
  const b = record(value);
  return { light: color(b.light), dark: color(b.dark) };
}

export function parseSurfaces(value: unknown): Surfaces {
  const v = record(value);
  const one = (x: unknown, d: Surface): Surface => {
    const r = record(x);
    return { background: hex(r.background, d.background), card: hex(r.card, d.card) };
  };
  return { light: one(v.light, DEFAULT_SURFACES.light), dark: one(v.dark, DEFAULT_SURFACES.dark) };
}

export function parseIcon(value: unknown): IconBrand {
  const v = record(value);
  return {
    tile: hex(v.tile, DEFAULT_ICON.tile),
    tileDark: hex(v.tile_dark, DEFAULT_ICON.tileDark),
    accent: hex(v.accent, DEFAULT_ICON.accent),
    image: asset(v.image, "icon"),
  };
}

export function parseShareImage(value: unknown): string | null {
  return asset(value, "share");
}

export function parseLogos(value: unknown): Logos {
  const l = record(value);
  const url = (v: unknown) => (typeof v === "string" && LOGO.test(v) ? v : null);
  return { light: url(l.light), dark: url(l.dark) };
}

function tokens(c: BrandColor): string {
  // Hover moves away from the button text colour, so contrast only improves.
  const towards = c.primaryFg === "#ffffff" ? "black" : "white";
  return (
    `--primary:${c.primary};--primary-fg:${c.primaryFg};--focus:${c.primary};` +
    `--primary-hover:color-mix(in srgb,${c.primary} 85%,${towards});`
  );
}

/** Background tokens; quiet fills and borders are mixed from the
 * backgrounds and the theme's text colour, so they always belong together. */
function surfaceTokens(s: Surface, theme: Theme): string {
  const ink = theme === "light" ? "#14171f" : "#ffffff";
  return (
    `--bg:${s.background};--surface:${s.card};` +
    `--surface-muted:color-mix(in srgb,${s.card} ${theme === "light" ? 95 : 92}%,${ink});` +
    `--border:color-mix(in srgb,${s.background} ${theme === "light" ? 86 : 80}%,${ink});`
  );
}

const same = (a: Surface, b: Surface) => a.background === b.background && a.card === b.card;

/** CSS that swaps the built-in colours for the chosen ones; "" for none. */
export function brandCss(brand: Brand, surfaces: Surfaces = DEFAULT_SURFACES): string {
  const light =
    (brand.light ? tokens(brand.light) : "") +
    (same(surfaces.light, DEFAULT_SURFACES.light) ? "" : surfaceTokens(surfaces.light, "light"));
  const dark =
    (brand.dark ? tokens(brand.dark) : "") +
    (same(surfaces.dark, DEFAULT_SURFACES.dark) ? "" : surfaceTokens(surfaces.dark, "dark"));
  let css = "";
  if (light) css += `:root{${light}}`;
  if (dark) {
    css += `:root[data-theme="dark"]{${dark}}`;
    css += `@media (prefers-color-scheme:dark){:root[data-theme="system"]{${dark}}}`;
  }
  return css;
}

type Theme = "light" | "dark";

/** The page and card backgrounds of each theme (theme.css); matches the API. */
export const SURFACES = {
  light: [DEFAULT_SURFACES.light.card, DEFAULT_SURFACES.light.background],
  dark: [DEFAULT_SURFACES.dark.card, DEFAULT_SURFACES.dark.background],
} as const;

/** Text drawn on each theme's backgrounds: body, secondary, error, success. */
export const TEXTS = {
  light: ["#14171f", "#4a5263", "#b42318", "#12733f"],
  dark: ["#eef1f6", "#a9b1c2", "#ff8a80", "#6fd49a"],
} as const;

/** Icon figure colour; tiles must stand out from it. */
export const ICON_FIGURE = "#ffffff";
export const MIN_GRAPHIC_CONTRAST = 3;
const TEXT_ON_BRAND = ["#ffffff", "#0b1020"] as const;
export const MIN_CONTRAST = 4.5;

function rgb(hex: string): [number, number, number] {
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as [number, number, number];
}

function luminance(hex: string): number {
  const [r, g, b] = rgb(hex).map((c) => {
    const v = c / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast ratio between two `#rrggbb` colours, 1 to 21. */
export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

/**
 * The same check the API makes: readable on both surfaces of the theme, and
 * a button text colour that is readable on it. `null` when the colour fails.
 */
export function checkBrand(
  value: string,
  theme: "light" | "dark",
  surfaces: readonly string[] = SURFACES[theme],
): BrandColor | null {
  const hex = value.trim().toLowerCase();
  if (!HEX.test(hex)) return null;
  if (!surfaces.every((s) => contrast(hex, s) >= MIN_CONTRAST)) return null;
  const best = [...TEXT_ON_BRAND]
    .map((t) => ({ t, c: contrast(hex, t) }))
    .filter((x) => x.c >= MIN_CONTRAST)
    .sort((x, y) => y.c - x.c)[0];
  return best ? { primary: hex, primaryFg: best.t } : null;
}

/** The API's check for a background: every kind of text stays readable. */
export function checkSurface(value: string, theme: "light" | "dark"): boolean {
  const hex = value.trim().toLowerCase();
  return HEX.test(hex) && TEXTS[theme].every((t) => contrast(hex, t) >= MIN_CONTRAST);
}

/** The API's check for an icon part against the colours around it. */
export function checkGraphic(value: string, against: readonly string[]): boolean {
  const hex = value.trim().toLowerCase();
  return HEX.test(hex) && against.every((a) => contrast(hex, a) >= MIN_GRAPHIC_CONTRAST);
}

/** A short version of everything the icons are made from, for addresses
 * that change when the icons do (FNV-1a). */
export function iconVersion(icon: IconBrand, shareImage: string | null, name: string): string {
  const text = JSON.stringify([icon, shareImage, name]);
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}
