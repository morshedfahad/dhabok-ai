import { describe, expect, it } from "vitest";

import { canMove } from "../objectives/step-thread";
import { limitLevel, limitPercent } from "./team-controls";

describe("monthly limits", () => {
  it("shows the share used, capped at 100", () => {
    expect(limitPercent(5, null)).toBeNull();
    expect(limitPercent(5, 0)).toBeNull();
    expect(limitPercent(25, 100)).toBe(25);
    expect(limitPercent(250, 100)).toBe(100);
  });

  it("warns from 80% and stops at the limit", () => {
    expect(limitLevel(79.9, 100)).toBe("ok");
    expect(limitLevel(80, 100)).toBe("warn");
    expect(limitLevel(99.99, 100)).toBe("warn");
    expect(limitLevel(100, 100)).toBe("over");
    expect(limitLevel(1e9, undefined)).toBe("ok");
  });
});

describe("moving a step", () => {
  it("only before it starts, or while it waits", () => {
    for (const s of ["registered", "queued", "suspended"]) expect(canMove(s)).toBe(true);
    for (const s of ["starting", "running", "waiting", "completed", "failed"])
      expect(canMove(s)).toBe(false);
  });
});
