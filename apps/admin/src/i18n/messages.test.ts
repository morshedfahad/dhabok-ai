import { knownErrorCodes, knownFieldCodes } from "@dhabok/ui/api-error";
import { describe, expect, it } from "vitest";

import { adminFieldCodes } from "@/lib/field-codes";
import { templateKeys } from "@/lib/templates";

import bn from "../../messages/bn-BD.json";
import en from "../../messages/en.json";

/** Every error the shared helpers can name has a message in both languages. */
describe.each([
  ["en", en],
  ["bn-BD", bn],
])("%s error messages", (_locale, catalog) => {
  const lookup = (root: unknown, key: string) =>
    key.split(".").reduce<unknown>((o, k) => (o as Record<string, unknown> | undefined)?.[k], root);

  it("covers every known error code and the fallback", () => {
    for (const code of [...knownErrorCodes, "generic"]) {
      expect(typeof lookup(catalog.errors, code), code).toBe("string");
    }
  });

  it("covers every known field error and the fallback", () => {
    for (const [field, codes] of [
      ...Object.entries(knownFieldCodes),
      ...Object.entries(adminFieldCodes),
    ]) {
      for (const code of codes) {
        expect(typeof lookup(catalog.fieldErrors, `${field}.${code}`), `${field}.${code}`).toBe(
          "string",
        );
      }
    }
    expect(typeof catalog.fieldErrors.invalid).toBe("string");
  });

  it("names every email template", () => {
    for (const key of templateKeys) {
      expect(typeof lookup(catalog.templates.names, key), key).toBe("string");
    }
  });
});
