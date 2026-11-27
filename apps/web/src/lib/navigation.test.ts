import { existsSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

import en from "../../messages/en.json";
import { isActive, primaryNav } from "./navigation";

const appDir = path.join(import.meta.dirname, "..", "app");

describe("primary navigation", () => {
  it("only links to pages that exist (no fake destinations)", () => {
    for (const item of primaryNav) {
      const segment = item.href === "/" ? "" : item.href.slice(1);
      const page = path.join(appDir, segment, "page.tsx");
      expect(existsSync(page), `${item.href} → ${page}`).toBe(true);
    }
  });

  it("has a translated label for every item", () => {
    for (const item of primaryNav) {
      expect(en.nav[item.labelKey]).toBeTruthy();
    }
  });

  it("has unique ids and hrefs", () => {
    expect(new Set(primaryNav.map((i) => i.id)).size).toBe(primaryNav.length);
    expect(new Set(primaryNav.map((i) => i.href)).size).toBe(primaryNav.length);
  });

  it("marks only the matching item as active", () => {
    const [home, status] = primaryNav;
    if (!home || !status) throw new Error("navigation is empty");
    expect(isActive(home, "/")).toBe(true);
    expect(isActive(home, "/status")).toBe(false);
    expect(isActive(status, "/status")).toBe(true);
    expect(isActive(status, "/status/history")).toBe(true);
    expect(isActive(status, "/statusx")).toBe(false);
  });
});
