import { describe, expect, it } from "vitest";

import { validThreshold } from "./alert-form";

describe("validThreshold", () => {
  it("matches what the API accepts", () => {
    expect(validThreshold("model_errors_per_hour", "20")).toBe(true);
    expect(validThreshold("tool_errors_per_hour", "1.5")).toBe(false);
    expect(validThreshold("cost_per_day", "12.5")).toBe(true);
    for (const bad of ["0", "-1", "1.", ".5", "1.23456", "1e3", ""]) {
      expect(validThreshold("cost_per_day", bad), bad).toBe(false);
    }
  });
});
