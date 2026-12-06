import { describe, expect, it } from "vitest";

import { moveStep, stepsFromTemplate, workflowConflict } from "./workflow-form";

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

describe("stepsFromTemplate", () => {
  const agents = [
    { id: "a1", name: "Writer" },
    { id: "a2", name: "Editor" },
  ];
  it("uses the suggested agent, else the first", () => {
    const tpl = {
      id: "t",
      name: "T",
      description: "",
      steps: [
        { instruction: "Draft", suggested_agent_id: "a2" },
        { instruction: "Edit", suggested_agent_id: "gone" },
        { instruction: "Check" },
      ],
    };
    expect(stepsFromTemplate(tpl, agents, 10)).toEqual([
      { agent_id: "a2", instruction: "Draft" },
      { agent_id: "a1", instruction: "Edit" },
      { agent_id: "a1", instruction: "Check" },
    ]);
    expect(stepsFromTemplate(tpl, agents, 2)).toHaveLength(2);
  });
});
