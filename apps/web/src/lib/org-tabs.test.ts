import { describe, expect, it } from "vitest";

import { orgTabs } from "./org-tabs";

describe("orgTabs", () => {
  it("follows the API's entries and skips ones without a page", () => {
    const tabs = orgTabs("t1", ["workspaces", "module:agents", "modules", "audit", "unknown"]);
    expect(tabs.map((t) => t.href)).toEqual([
      "/orgs/t1",
      "/orgs/t1/agents",
      "/orgs/t1/modules",
      "/orgs/t1/audit",
    ]);
    expect(orgTabs("t1", ["module:later"])).toEqual([]);
    expect(orgTabs("t1", ["module:monitoring"]).map((t) => t.href)).toEqual([
      "/orgs/t1/monitoring",
    ]);
    expect(orgTabs("t1", ["module:tools"]).map((t) => t.href)).toEqual(["/orgs/t1/connections"]);
    expect(orgTabs("t1", ["module:workflows"]).map((t) => t.href)).toEqual(["/orgs/t1/workflows"]);
    expect(orgTabs("t1", ["module:workforce"]).map((t) => t.href)).toEqual(["/orgs/t1/objectives"]);
    expect(orgTabs("t1", ["module:knowledge"]).map((t) => t.href)).toEqual(["/orgs/t1/knowledge"]);
  });

  it("marks the active tab, including sub-pages", () => {
    const [overview, members] = orgTabs("t1", ["workspaces", "members"]);
    expect(overview?.match("/orgs/t1")).toBe(true);
    expect(overview?.match("/orgs/t1/workspaces/w1")).toBe(true);
    expect(overview?.match("/orgs/t1/members")).toBe(false);
    expect(members?.match("/orgs/t1/members")).toBe(true);
    expect(members?.match("/orgs/t1/membersx")).toBe(false);
    const [agents] = orgTabs("t1", ["module:agents"]);
    expect(agents?.match("/orgs/t1/agents/w1/a1")).toBe(true);
    const [workforce] = orgTabs("t1", ["module:workforce"]);
    expect(workforce?.match("/orgs/t1/departments")).toBe(true);
    expect(workforce?.match("/orgs/t1/departmentsx")).toBe(false);
    expect(workforce?.match("/orgs/t1/artifacts/w1/a1")).toBe(true);
    expect(workforce?.match("/orgs/t1/approvals")).toBe(true);
    expect(workforce?.match("/orgs/t1/workforce-setup")).toBe(true);
  });
});
