import { describe, expect, it } from "vitest";

import { hueFor, initials } from "./member-avatar";

describe("member avatars", () => {
  it("uses the first letters of the first two words", () => {
    expect(initials("Fact checker")).toBe("FC");
    expect(initials("  copywriter ")).toBe("C");
    expect(initials("কপি রাইটার")).toBe("কর");
    expect(initials("")).toBe("?");
  });
  it("gives each id the same colour every time", () => {
    expect(hueFor("abc")).toBe(hueFor("abc"));
    expect(hueFor("abc")).toBeGreaterThanOrEqual(0);
    expect(hueFor("abc")).toBeLessThan(360);
  });
});
