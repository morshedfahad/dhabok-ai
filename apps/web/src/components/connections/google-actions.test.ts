import { describe, expect, it } from "vitest";

import { safeConsentUrl } from "./google-actions";

describe("safeConsentUrl", () => {
  it("follows only https addresses", () => {
    expect(safeConsentUrl("https://accounts.google.com/o/oauth2/v2/auth?x=1")).toBe(
      "https://accounts.google.com/o/oauth2/v2/auth?x=1",
    );
    expect(safeConsentUrl("javascript:alert(1)")).toBeNull();
    expect(safeConsentUrl("http://example.com")).toBeNull();
    expect(safeConsentUrl("not a url")).toBeNull();
  });
});
