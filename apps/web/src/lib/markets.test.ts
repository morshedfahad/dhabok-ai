import { describe, expect, it } from "vitest";

import { holdingValue, pickMarket, researchGoal, trend } from "./markets";

describe("markets", () => {
  it("picks the market", () => {
    const list = [{ market: "dse" }, { market: "us" }];
    expect(pickMarket(list, "us")).toBe("us");
    expect(pickMarket(list, "xx")).toBe("dse");
    expect(pickMarket([], "us")).toBeNull();
  });

  it("shows the trend", () => {
    expect(trend("1.2")).toBe("up");
    expect(trend("-0.13")).toBe("down");
    expect(trend("0")).toBe("flat");
    expect(trend(null)).toBe("flat");
  });

  it("values holdings", () => {
    expect(holdingValue(60, "245")).toBe(14_700);
    expect(holdingValue(60, null)).toBeNull();
  });

  it("writes the research goal", () => {
    const t = (v: Record<string, string>) => `${v.symbol}|${v.market}|${v.price}|${v.news}`;
    expect(researchGoal(t, "GP", "DSE", "232.1", ["a", "b"])).toBe("GP|DSE|232.1|- a\n- b");
    expect(researchGoal(t, "GP", "DSE", null, [])).toBe("GP|DSE|?|-");
  });
});
