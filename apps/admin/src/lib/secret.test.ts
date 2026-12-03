import { describe, expect, it } from "vitest";

import { groupSecret } from "./secret";

describe("groupSecret", () => {
  it("groups by four without a trailing space", () => {
    expect(groupSecret("ABCDEFGHIJ")).toBe("ABCD EFGH IJ");
    expect(groupSecret("ABCDEFGH")).toBe("ABCD EFGH");
    expect(groupSecret("")).toBe("");
  });
});
