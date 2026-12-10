import { describe, expect, it } from "vitest";

import { adminNav, isActive, P, visibleNav } from "./permissions";

describe("admin menu", () => {
  it("shows only the sections the staff member's permissions allow", () => {
    const support = {
      permissions: [P.access, P.usersRead, P.tenantsRead, P.modulesRead, P.auditRead],
    };
    expect(visibleNav(support).map((i) => i.id)).toEqual([
      "overview",
      "users",
      "organizations",
      "support",
      "modules",
      "bundles",
      "markets",
      "audit",
    ]);
    expect(visibleNav({ permissions: [] })).toEqual([]);
    expect(visibleNav({ permissions: [P.monitoringRead] }).map((i) => i.id)).toEqual([
      "monitoring",
    ]);
    const security = { permissions: [P.access, P.settingsRead, P.aiRead, P.auditRead] };
    expect(visibleNav(security).map((i) => i.id)).toEqual([
      "overview",
      "ai",
      "agentTemplates",
      "workflowTemplates",
      "tools",
      "capabilities",
      "departmentTemplates",
      "workforce",
      "knowledge",
      "workflows",
      "settings",
      "languages",
      "branding",
      "emails",
      "help",
      "audit",
    ]);
  });

  it("marks the current section, including pages inside it", () => {
    expect(isActive("/", "/")).toBe(true);
    expect(isActive("/", "/users")).toBe(false);
    expect(isActive("/users", "/users/abc")).toBe(true);
    expect(isActive("/users", "/usersx")).toBe(false);
  });
});

describe("admin menu groups", () => {
  it("keeps each group's sections together", () => {
    const seen: string[] = [];
    for (const item of adminNav) {
      if (seen.at(-1) !== item.group) {
        expect(seen, item.id).not.toContain(item.group);
        seen.push(item.group);
      }
    }
    expect(seen).toEqual(["start", "people", "features", "ai", "money", "site", "activity"]);
  });
});
