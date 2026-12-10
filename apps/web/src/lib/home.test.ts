import { describe, expect, it } from "vitest";

import { homeCounts, setupChecklist } from "./home";
import type { ObjectiveStatus, ObjectiveView } from "./types";

const goal = (status: ObjectiveStatus) => ({ status }) as ObjectiveView;

describe("home tiles", () => {
  it("counts goals by what they need", () => {
    const goals = (
      ["running", "waiting", "planning", "awaiting_confirmation", "completed", "failed"] as const
    ).map(goal);
    expect(homeCounts(goals, 2)).toEqual({ approvals: 2, toConfirm: 1, running: 3, done: 1 });
    expect(homeCounts([], 0)).toEqual({ approvals: 0, toConfirm: 0, running: 0, done: 0 });
  });
});

describe("setup checklist", () => {
  it("lists every step in order and counts the finished ones", () => {
    const c = setupChecklist({ team: true, goal: true });
    expect(c.steps.map((s) => s.key)).toEqual(["team", "knowledge", "goal", "invite", "chat"]);
    expect([c.finished, c.total]).toEqual([2, 5]);
    expect(setupChecklist({}).finished).toBe(0);
  });
});
