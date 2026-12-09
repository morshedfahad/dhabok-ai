import { describe, expect, it } from "vitest";

import { safeNext, signInUrl, twoStepUrl } from "./safe-next";

describe("safeNext (open-redirect guard)", () => {
  it("keeps same-site paths", () => {
    expect(safeNext("/orgs/abc")).toBe("/orgs/abc");
    expect(safeNext("/invitations/accept?token=x")).toBe("/invitations/accept?token=x");
  });

  it("rejects other sites and tricks that browsers treat as other sites", () => {
    for (const bad of [
      "https://evil.example",
      "//evil.example",
      "/\\evil.example",
      "/ok\\..\\evil",
      "javascript:alert(1)",
      "evil.example/path",
      "/\u0000x",
      "/\tx",
    ]) {
      expect(safeNext(bad), bad).toBe("/orgs");
    }
  });

  it("falls back on empty, missing, array and overly long values", () => {
    expect(safeNext(undefined)).toBe("/orgs");
    expect(safeNext("")).toBe("/orgs");
    expect(safeNext(["/a", "/b"])).toBe("/a");
    expect(safeNext(`/${"a".repeat(600)}`)).toBe("/orgs");
    expect(safeNext(null, "/")).toBe("/");
  });

  it("builds an encoded sign-in URL", () => {
    expect(signInUrl("/orgs/1?x=1")).toBe("/sign-in?next=%2Forgs%2F1%3Fx%3D1");
    expect(signInUrl("//evil")).toBe("/sign-in?next=%2Forgs");
  });
});

describe("twoStepUrl", () => {
  it("returns to a safe path after two-step verification", () => {
    expect(twoStepUrl("/orgs/1")).toBe("/two-step?next=%2Forgs%2F1");
    expect(twoStepUrl("//evil.test")).toBe("/two-step?next=%2Forgs");
  });
});
