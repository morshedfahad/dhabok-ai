import { describe, expect, it } from "vitest";

import { isSecureRequest } from "./secure-cookie";

describe("isSecureRequest", () => {
  it("marks cookies Secure only over HTTPS", () => {
    expect(isSecureRequest("https")).toBe(true);
    expect(isSecureRequest("HTTPS")).toBe(true);
    expect(isSecureRequest("https, http")).toBe(true);
  });

  it("does not mark them Secure over plain HTTP, so http://<ip> keeps preferences", () => {
    expect(isSecureRequest("http")).toBe(false);
    expect(isSecureRequest(null)).toBe(false);
    expect(isSecureRequest("")).toBe(false);
  });
});
