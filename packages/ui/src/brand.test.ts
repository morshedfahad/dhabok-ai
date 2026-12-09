import { describe, expect, it } from "vitest";

import {
  brandCss,
  checkBrand,
  checkGraphic,
  checkSurface,
  contrast,
  DEFAULT_SURFACES,
  iconVersion,
  DEFAULT_ICON,
  parseBrand,
  parseIcon,
  parseLogos,
} from "./brand";

describe("parseBrand", () => {
  it("keeps well-formed colours only", () => {
    expect(
      parseBrand({
        light: { primary: "#0b7a4b", primary_fg: "#ffffff" },
        dark: { primary: "red;}body{x", primary_fg: "#0b1020" },
      }),
    ).toEqual({ light: { primary: "#0b7a4b", primaryFg: "#ffffff" }, dark: null });
    expect(parseBrand(null)).toEqual({ light: null, dark: null });
  });
});

describe("parseLogos", () => {
  it("accepts only the API's own logo addresses", () => {
    expect(
      parseLogos({
        light: "/api/v1/site/logo/light?v=0a1b2c",
        dark: "https://evil.example/x.svg",
      }),
    ).toEqual({ light: "/api/v1/site/logo/light?v=0a1b2c", dark: null });
  });
});

describe("brandCss", () => {
  it("is empty with no brand colours", () => {
    expect(brandCss({ light: null, dark: null })).toBe("");
  });

  it("sets light and dark tokens, with hover moving away from the text colour", () => {
    const css = brandCss({
      light: { primary: "#0b7a4b", primaryFg: "#ffffff" },
      dark: { primary: "#6fd49a", primaryFg: "#0b1020" },
    });
    expect(css).toContain(":root{--primary:#0b7a4b;--primary-fg:#ffffff");
    expect(css).toContain("color-mix(in srgb,#0b7a4b 85%,black)");
    expect(css).toContain(':root[data-theme="dark"]{--primary:#6fd49a');
    expect(css).toContain("color-mix(in srgb,#6fd49a 85%,white)");
    expect(css).toContain('@media (prefers-color-scheme:dark){:root[data-theme="system"]');
  });
});

describe("checkBrand", () => {
  it("matches the API: today's colours pass, pale or dark ones do not", () => {
    expect(checkBrand("#1F5FD1", "light")).toEqual({ primary: "#1f5fd1", primaryFg: "#ffffff" });
    expect(checkBrand("#7aa7ff", "dark")).toEqual({ primary: "#7aa7ff", primaryFg: "#0b1020" });
    expect(checkBrand("#ffd400", "light")).toBeNull();
    expect(checkBrand("#1f2a44", "dark")).toBeNull();
    expect(checkBrand("blue", "light")).toBeNull();
    expect(contrast("#ffffff", "#000000")).toBeCloseTo(21);
  });
});

describe("backgrounds and icon colours", () => {
  it("adds background tokens only when they differ from the built-in ones", () => {
    expect(brandCss({ light: null, dark: null }, DEFAULT_SURFACES)).toBe("");
    const css = brandCss(
      { light: null, dark: null },
      { ...DEFAULT_SURFACES, light: { background: "#ffffff", card: "#fafafa" } },
    );
    expect(css).toContain(":root{--bg:#ffffff;--surface:#fafafa;");
    expect(css).not.toContain("data-theme");
  });

  it("refuses backgrounds that make text hard to read", () => {
    expect(checkSurface("#fdfcf3", "light")).toBe(true);
    expect(checkSurface("#9ca3af", "light")).toBe(false);
    expect(checkSurface("#0e1b26", "dark")).toBe(true);
    expect(checkSurface("#64748b", "dark")).toBe(false);
  });

  it("needs icon parts to stand out from each other", () => {
    expect(checkGraphic("#234e70", ["#ffffff"])).toBe(true);
    expect(checkGraphic("#fbf8be", ["#ffffff"])).toBe(false);
    expect(checkGraphic("#fbf8be", ["#234e70", "#3a73a0"])).toBe(true);
  });

  it("accepts only the API's own icon address", () => {
    expect(parseIcon({ image: "https://evil.example/i.svg" }).image).toBeNull();
    expect(parseIcon({ image: "/api/v1/site/logo/light?v=ab" }).image).toBeNull();
    expect(parseIcon(null)).toEqual(DEFAULT_ICON);
  });

  it("changes the icon version when the icon changes", () => {
    const a = iconVersion(DEFAULT_ICON, null, "Dhabok AI");
    expect(a).toMatch(/^[0-9a-f]{8}$/);
    expect(iconVersion({ ...DEFAULT_ICON, tile: "#1e3a8a" }, null, "Dhabok AI")).not.toBe(a);
    expect(iconVersion(DEFAULT_ICON, null, "Dhabok AI")).toBe(a);
  });
});
