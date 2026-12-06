import { describe, expect, it } from "vitest";

import { moveStep, workflowConflict } from "./workflow-form";

describe("moveStep", () => {
  it("moves a step up or down", () => {
    expect(moveStep(["a", "b", "c"], 2, -1)).toEqual(["a", "c", "b"]);
    expect(moveStep(["a", "b", "c"], 0, 1)).toEqual(["b", "a", "c"]);
  });
  it("leaves the list alone past either end", () => {
    expect(moveStep(["a", "b"], 0, -1)).toEqual(["a", "b"]);
    expect(moveStep(["a", "b"], 1, 1)).toEqual(["a", "b"]);
  });
});

describe("workflowConflict", () => {
  it("knows the workflow conflicts", () => {
    expect(workflowConflict({ reason: "too_many_active_runs" })).toBe("too_many_active_runs");
    expect(workflowConflict({ reason: "other" })).toBeNull();
    expect(workflowConflict(undefined)).toBeNull();
  });
});
