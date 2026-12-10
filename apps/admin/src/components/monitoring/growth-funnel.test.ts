import { describe, expect, it } from "vitest";

import { funnelRows } from "./growth-funnel";

const f = {
  days: 30,
  signed_up: 10,
  verified: 8,
  in_organization: 6,
  has_team: 5,
  first_goal: 4,
  first_result: 2,
  came_back: 3,
};

describe("growth funnel", () => {
  it("gives each step its share of sign-ups", () => {
    const rows = funnelRows(f);
    expect(rows.map((r) => r.key)[0]).toBe("signed_up");
    expect(rows.find((r) => r.key === "first_result")?.share).toBe(0.2);
    expect(funnelRows({ ...f, signed_up: 0 }).every((r) => r.share === 0)).toBe(true);
  });
});
