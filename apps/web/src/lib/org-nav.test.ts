import { describe, expect, it } from "vitest";

import { inSection, matches, orgIdOf, orgSections, phoneBar, sectionHref } from "./org-nav";

const ORG = "0192f1d4-7c1a-7b3e-9a1b-1234567890ab";

describe("org navigation", () => {
  it("builds grouped sections from the entries, with Kotha ko for everyone", () => {
    const ids = orgSections(["workspaces", "module:workforce", "members", "module:agents"]).map(
      (s) => s.id,
    );
    expect(ids).toEqual([
      "overview",
      "kotha",
      "goals",
      "approvals",
      "files",
      "teams",
      "agents",
      "customerChat",
      "members",
    ]);
    expect(orgSections(["unknown"]).map((s) => s.id)).toEqual(["kotha"]);
  });

  it("knows which section a page is in", () => {
    const [overview, , goals] = orgSections(["workspaces", "module:workforce"]);
    if (!overview || !goals) throw new Error("missing");
    expect(sectionHref(ORG, goals)).toBe(`/orgs/${ORG}/objectives`);
    expect(inSection(ORG, goals, `/orgs/${ORG}/objectives/abc`)).toBe(true);
    expect(inSection(ORG, goals, `/orgs/${ORG}/workforce-setup`)).toBe(true);
    expect(inSection(ORG, goals, `/orgs/${ORG}/objectivesx`)).toBe(false);
    expect(inSection(ORG, overview, `/orgs/${ORG}`)).toBe(true);
    expect(inSection(ORG, overview, `/orgs/${ORG}/workspaces/x`)).toBe(true);
    expect(inSection(ORG, overview, `/orgs/${ORG}/agents`)).toBe(false);
  });

  it("finds the organization in an address", () => {
    expect(orgIdOf(`/orgs/${ORG}/agents`)).toBe(ORG);
    expect(orgIdOf(`/orgs/${ORG}`)).toBe(ORG);
    expect(orgIdOf("/orgs")).toBeNull();
    expect(orgIdOf("/orgs/new")).toBeNull();
  });

  it("fills the phone bar with four places", () => {
    const full = orgSections(["workspaces", "module:workforce", "members"]);
    expect(phoneBar(full).map((s) => s.id)).toEqual(["overview", "goals", "kotha", "approvals"]);
    const small = orgSections(["workspaces", "members", "audit"]);
    expect(phoneBar(small).map((s) => s.id)).toEqual(["overview", "members", "kotha", "audit"]);
  });

  it("matches any typed words in any order", () => {
    expect(matches("AI Workforce goals", "goals ai")).toBe(true);
    expect(matches("Approvals", "appr")).toBe(true);
    expect(matches("Approvals", "goal")).toBe(false);
    expect(matches("Anything", "  ")).toBe(true);
  });
});
