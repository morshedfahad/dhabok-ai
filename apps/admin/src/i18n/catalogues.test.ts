import { describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { compare } from "../../../../packages/ui/scripts/check-messages.mjs";
import bn from "../../messages/bn-BD.json";
import en from "../../messages/en.json";
import { resolveLocale, resolveTheme } from "./config";

type Compare = (catalogs: Record<string, unknown>) => string[];

describe("admin message catalogues", () => {
  it("en and bn-BD have identical keys and placeholders", () => {
    expect((compare as Compare)({ en, "bn-BD": bn })).toEqual([]);
  });

  it("ignores unknown preference values", () => {
    expect(resolveLocale("fr")).toBe("en");
    expect(resolveLocale("bn-BD")).toBe("bn-BD");
    expect(resolveTheme("<script>")).toBe("system");
  });
});
