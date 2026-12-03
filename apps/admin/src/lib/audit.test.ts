import { describe, expect, it } from "vitest";

import { actionKey, detailsText } from "./audit";

describe("audit helpers", () => {
  it("turns actions into message keys", () => {
    expect(actionKey("admin.user.status_changed")).toBe("admin_user_status_changed");
  });

  it("shows details as short text", () => {
    expect(detailsText({ from: "active", to: "disabled", sessions_revoked: 2 })).toBe(
      "from: active, to: disabled, sessions_revoked: 2",
    );
    expect(detailsText({})).toBe("");
  });
});
