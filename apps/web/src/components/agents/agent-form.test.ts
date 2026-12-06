import { describe, expect, it } from "vitest";

import { toggleTool } from "./agent-form";

describe("toggleTool", () => {
  it("adds once, keeps order, and removes", () => {
    expect(toggleTool(["a"], "b", true)).toEqual(["a", "b"]);
    expect(toggleTool(["a", "b"], "a", true)).toEqual(["a", "b"]);
    expect(toggleTool(["a", "b"], "a", false)).toEqual(["b"]);
  });
});
