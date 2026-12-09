import { describe, expect, it } from "vitest";

import { googleOutcome, googleStartUrl } from "./google-sign-in";

describe("Google sign-in", () => {
  it("starts at the API with where to go next and the language", () => {
    expect(googleStartUrl("/orgs?x=1", "bn-BD")).toBe(
      "/api/v1/auth/google/start?next=%2Forgs%3Fx%3D1&locale=bn-BD",
    );
  });

  it("knows only the outcomes the API sends", () => {
    expect(googleOutcome("failed")).toBe("failed");
    expect(googleOutcome(["closed", "x"])).toBe("closed");
    expect(googleOutcome("other")).toBeNull();
    expect(googleOutcome(undefined)).toBeNull();
  });
});
