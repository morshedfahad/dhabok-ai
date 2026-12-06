import { describe, expect, it } from "vitest";

import { validThreshold } from "./alert-rules";

describe("validThreshold", () => {
  it("matches what the API accepts", () => {
    expect(validThreshold("failures_per_hour", "3")).toBe(true);
    expect(validThreshold("failures_per_hour", "1.5")).toBe(false);
    expect(validThreshold("credits_per_day", " 250.5 ")).toBe(true);
    expect(validThreshold("low_balance", "0.0001")).toBe(true);
    for (const bad of ["0", "-1", "1.", ".5", "1.23456", "1e3", "", "2000000000"]) {
      expect(validThreshold("credits_per_day", bad), bad).toBe(false);
    }
  });
});
