import { describe, expect, it } from "vitest";

import { contentSecurityPolicy, makeNonce } from "./csp";

describe("content security policy", () => {
  it("makes a fresh nonce each time", () => {
    const a = makeNonce();
    expect(a).toMatch(/^[A-Za-z0-9+/]{22}==$/);
    expect(makeNonce()).not.toBe(a);
  });

  it("allows only scripts with the nonce", () => {
    const nonce = makeNonce();
    const policy = contentSecurityPolicy(nonce);
    expect(policy).toContain(`script-src 'self' 'nonce-${nonce}' 'strict-dynamic'`);
    expect(policy).toContain(`style-src-elem 'self' 'nonce-${nonce}'`);
    expect(policy).toContain("frame-ancestors 'none'");
    expect(policy).toContain("object-src 'none'");
    expect(policy).not.toContain("unsafe-eval");
    expect(policy).not.toMatch(/script-src[^;]*unsafe-inline/);
  });

  it("allows eval only in development", () => {
    expect(contentSecurityPolicy(makeNonce(), true)).toContain("'unsafe-eval'");
  });

  it("refuses a nonce that could change the policy", () => {
    expect(() => contentSecurityPolicy("x'; script-src *")).toThrow();
    expect(() => contentSecurityPolicy("")).toThrow();
  });

  it("lets only listed sites frame a chat box", () => {
    const n = makeNonce();
    expect(contentSecurityPolicy(n, false, ["https://shop.example.com"])).toContain(
      "frame-ancestors https://shop.example.com",
    );
    expect(contentSecurityPolicy(n, false, ["*", "https://a.com/x;script-src *"])).toContain(
      "frame-ancestors 'none'",
    );
  });
});
