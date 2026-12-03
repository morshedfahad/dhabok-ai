/**
 * Branding from `GET /api/v1/site`: brand colours and logo addresses. The API
 * checks colours for contrast before saving; this file checks the shape again,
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

const HEX = /^#[0-9a-f]{6}$/;
const LOGO = /^\/api\/v1\/site\/logo\/(light|dark)\?v=[0-9a-f]{1,64}$/;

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

/** CSS that swaps the built-in brand colour for the chosen ones; "" for none. */
export function brandCss(brand: Brand): string {
  let css = "";
  if (brand.light) css += `:root{${tokens(brand.light)}}`;
  if (brand.dark) {
    const t = tokens(brand.dark);
    css += `:root[data-theme="dark"]{${t}}`;
    css += `@media (prefers-color-scheme:dark){:root[data-theme="system"]{${t}}}`;
  }
  return css;
}

/** The page and card backgrounds of each theme (theme.css); matches the API. */
export const SURFACES = {
  light: ["#ffffff", "#f7f8fa"],
  dark: ["#171b23", "#0f1218"],
} as const;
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
export function checkBrand(value: string, theme: "light" | "dark"): BrandColor | null {
  const hex = value.trim().toLowerCase();
  if (!HEX.test(hex)) return null;
  if (!SURFACES[theme].every((s) => contrast(hex, s) >= MIN_CONTRAST)) return null;
  const best = [...TEXT_ON_BRAND]
    .map((t) => ({ t, c: contrast(hex, t) }))
    .filter((x) => x.c >= MIN_CONTRAST)
    .sort((x, y) => y.c - x.c)[0];
  return best ? { primary: hex, primaryFg: best.t } : null;
}
