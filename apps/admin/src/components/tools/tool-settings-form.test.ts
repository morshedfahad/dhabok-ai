import { describe, expect, it } from "vitest";

import { parseDomains } from "./tool-settings-form";

describe("parseDomains", () => {
  it("splits on lines, commas and spaces and drops blanks", () => {
    expect(parseDomains("api.example.com\n\n weather.gov, x.org  y.net ")).toEqual([
      "api.example.com",
      "weather.gov",
      "x.org",
      "y.net",
    ]);
    expect(parseDomains("   ")).toEqual([]);
  });
});
