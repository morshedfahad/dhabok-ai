import { describe, expect, it } from "vitest";

import en from "../../messages/en.json";
import { errorMessageKey, fieldMessageKey, parseApiError } from "./api-error";

describe("parseApiError", () => {
  it("reads the API error envelope with field details", () => {
    const e = parseApiError(422, {
      error: {
        code: "validation_failed",
        message: "Some fields are invalid.",
        request_id: "req-1",
        details: { fields: [{ field: "email", code: "invalid" }, { bad: true }] },
      },
    });
    expect(e).toEqual({
      status: 422,
      code: "validation_failed",
      fields: [{ field: "email", code: "invalid" }],
      requestId: "req-1",
    });
  });

  it("tolerates bodies that aren't the envelope", () => {
    expect(parseApiError(502, "<html>").code).toBe("internal");
    expect(parseApiError(0, null).code).toBe("network");
  });
});

describe("message keys", () => {
  it("maps every known error code to a translated message", () => {
    for (const code of ["invalid_credentials", "rate_limited", "network", "something_new"]) {
      const key = errorMessageKey({ status: 400, code, fields: [], requestId: null });
      expect(en.errors[key as keyof typeof en.errors], code).toBeTruthy();
    }
  });

  it("maps field errors to translated messages, with a fallback", () => {
    const lookup = (key: string) =>
      key.split(".").reduce<unknown>((o, k) => (o as Record<string, unknown>)?.[k], en.fieldErrors);
    for (const f of [
      { field: "password", code: "breached" },
      { field: "new_password", code: "too_short" },
      { field: "role", code: "not_allowed_for_workspace" },
      { field: "email", code: "brand_new_code" },
      { field: "unknown_field", code: "invalid" },
    ]) {
      expect(typeof lookup(fieldMessageKey(f)), JSON.stringify(f)).toBe("string");
    }
  });
});
