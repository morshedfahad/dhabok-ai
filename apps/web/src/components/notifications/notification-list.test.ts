import { describe, expect, it } from "vitest";

import { safeLink } from "./notification-list";

describe("notification links", () => {
  it("follows only paths inside the site", () => {
    expect(safeLink("/orgs/a/objectives/b/c")).toBe("/orgs/a/objectives/b/c");
    expect(safeLink("https://evil.example/orgs/a")).toBe("/");
    expect(safeLink("//evil.example")).toBe("/");
    expect(safeLink("/orgs/a?x=<script>")).toBe("/");
  });
});
