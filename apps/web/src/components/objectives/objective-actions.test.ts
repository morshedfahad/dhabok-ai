import { describe, expect, it } from "vitest";

import { objectiveConflict } from "./objective-actions";

describe("objectiveConflict", () => {
  it("names the conflicts the page explains", () => {
    expect(objectiveConflict({ reason: "plan_outdated" })).toBe("plan_outdated");
    expect(objectiveConflict({ reason: "too_many_planning" })).toBe("too_many_planning");
  });

  it("ignores anything else", () => {
    expect(objectiveConflict({ reason: "something_new" })).toBeNull();
    expect(objectiveConflict(undefined)).toBeNull();
  });
});
