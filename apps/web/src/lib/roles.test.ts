import { describe, expect, it } from "vitest";

import { invitableRoles } from "./roles";

const role = (key: string) => ({ key, kind: "tenant", scope_level: "tenant", permissions: [] });

describe("invitableRoles", () => {
  it("lists every role from the API, with member first", () => {
    expect(invitableRoles([role("auditor"), role("member"), role("custom_role")])).toEqual([
      "member",
      "auditor",
      "custom_role",
    ]);
  });

  it("is empty when the list couldn't be loaded", () => {
    expect(invitableRoles([])).toEqual([]);
  });
});
