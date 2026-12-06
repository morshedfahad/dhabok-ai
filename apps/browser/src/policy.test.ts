import { describe, expect, it } from "vitest";

import {
  checkPageUrl,
  clampText,
  hostAllowed,
  isPublicAddress,
  parseReadRequest,
} from "./policy.ts";

describe("policy", () => {
  it("allows a domain and the names below it only", () => {
    expect(hostAllowed("docs.example.com", ["example.com"])).toBe(true);
    expect(hostAllowed("example.com.", ["example.com"])).toBe(true);
    expect(hostAllowed("evilexample.com", ["example.com"])).toBe(false);
    expect(hostAllowed("example.com.evil.net", ["example.com"])).toBe(false);
    expect(hostAllowed("example.com", [""])).toBe(false);
  });

  it("knows private and public addresses", () => {
    for (const bad of [
      "10.0.0.1",
      "127.0.0.1",
      "169.254.169.254",
      "172.20.0.5",
      "192.168.1.1",
      "100.64.0.1",
      "0.0.0.0",
      "::1",
      "fd00::1",
      "fe80::1",
      "::ffff:10.0.0.1",
      "not-an-ip",
    ]) {
      expect(isPublicAddress(bad), bad).toBe(false);
    }
    for (const good of ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"]) {
      expect(isPublicAddress(good), good).toBe(true);
    }
  });

  it("checks page addresses", () => {
    const allowed = ["example.com"];
    expect(checkPageUrl("https://www.example.com/a", allowed)).toBeNull();
    expect(checkPageUrl("http://example.com/", allowed)).toBe("invalid_address");
    expect(checkPageUrl("https://8.8.8.8/", allowed)).toBe("invalid_address");
    expect(checkPageUrl("https://[::1]/", allowed)).toBe("invalid_address");
    expect(checkPageUrl("https://u:p@example.com/", allowed)).toBe("invalid_address");
    expect(checkPageUrl("https://other.org/", allowed)).toBe("domain_not_allowed");
    expect(checkPageUrl("nonsense", allowed)).toBe("invalid_address");
  });

  it("cuts long text and checks requests", () => {
    expect(clampText("abcdef", 3)).toEqual({ text: "abc", truncated: true });
    expect(clampText(" a\n\n\n\nb ", 10)).toEqual({ text: "a\n\nb", truncated: false });
    const ok = {
      url: "https://x.com",
      allowed_domains: ["x.com"],
      timeout_ms: 5000,
      max_chars: 100,
    };
    expect(parseReadRequest(ok)?.timeoutMs).toBe(5000);
    expect(parseReadRequest({ ...ok, timeout_ms: 10 })).toBeNull();
    expect(parseReadRequest({ ...ok, allowed_domains: "x.com" })).toBeNull();
    expect(parseReadRequest(null)).toBeNull();
  });
});
