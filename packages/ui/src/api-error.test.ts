import { describe, expect, it } from "vitest";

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
      details: { fields: [{ field: "email", code: "invalid" }, { bad: true }] },
    });
  });

  it("keeps details such as whether two-step verification is set up", () => {
    const e = parseApiError(403, { error: { code: "mfa_required", details: { enrolled: false } } });
    expect(e.code).toBe("mfa_required");
    expect(e.details).toEqual({ enrolled: false });
    expect(parseApiError(403, { error: { code: "forbidden" } })).not.toHaveProperty("details");
  });

  it("tolerates bodies that aren't the envelope", () => {
    expect(parseApiError(502, "<html>").code).toBe("internal");
    expect(parseApiError(0, null).code).toBe("network");
  });
});

describe("message keys", () => {
  it("uses the code for known errors and `generic` for others", () => {
    const key = (code: string) =>
      errorMessageKey({ status: 400, code, fields: [], requestId: null });
    expect(key("invalid_credentials")).toBe("invalid_credentials");
    expect(key("mfa_required")).toBe("mfa_required");
    expect(key("something_new")).toBe("generic");
  });

  it("uses field.code for known field errors and `invalid` for others", () => {
    expect(fieldMessageKey({ field: "password", code: "breached" })).toBe("password.breached");
    expect(fieldMessageKey({ field: "email", code: "brand_new_code" })).toBe("invalid");
    expect(fieldMessageKey({ field: "host", code: "invalid" }, { host: ["invalid"] })).toBe(
      "host.invalid",
    );
    expect(fieldMessageKey({ field: "host", code: "other" }, { host: ["invalid"] })).toBe(
      "invalid",
    );
    expect(fieldMessageKey({ field: "unknown_field", code: "invalid" })).toBe("invalid");
  });
});
