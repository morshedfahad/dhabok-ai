import { describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { compare } from "../../../../packages/ui/scripts/check-messages.mjs";
import bn from "../../messages/bn-BD.json";
import en from "../../messages/en.json";
import { resolveLocale, resolveSidebar, resolveTheme } from "./config";

type Compare = (catalogs: Record<string, unknown>) => string[];
const check = compare as Compare;

describe("message catalogues", () => {
  it("en and bn-BD have identical keys and placeholders", () => {
    expect(check({ en, "bn-BD": bn })).toEqual([]);
  });

  it("detects a missing Bangla key", () => {
    const broken = structuredClone(bn) as unknown as Record<string, Record<string, unknown>>;
    delete broken.nav?.home;
    expect(check({ en, "bn-BD": broken })).toContain("bn-BD: missing key nav.home");
  });

  it("detects a changed placeholder", () => {
    const broken = structuredClone(bn) as unknown as Record<string, Record<string, unknown>>;
    if (broken.status) broken.status.requestId = "আইডি: {other}";
    expect(check({ en, "bn-BD": broken })).toContain(
      "bn-BD: placeholders differ for status.requestId",
    );
  });
});

describe("preference cookies", () => {
  it("accept only known values", () => {
    expect(resolveLocale("bn-BD")).toBe("bn-BD");
    expect(resolveLocale("<script>")).toBe("en");
    expect(resolveLocale(undefined)).toBe("en");
    expect(resolveTheme("dark")).toBe("dark");
    expect(resolveTheme("purple")).toBe("system");
    expect(resolveSidebar("collapsed")).toBe("collapsed");
    expect(resolveSidebar("1")).toBe("expanded");
  });
});
