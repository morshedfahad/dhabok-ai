import { describe, expect, it } from "vitest";

import { mcpError } from "./mcp-import-form";

describe("mcpError", () => {
  it("names the server's failure, then the field", () => {
    const field = (f: string, code: string) => ({
      code: "validation_failed",
      details: { fields: [{ field: f, code }] },
    });
    expect(mcpError(field("url", "domain_not_allowed"))).toBe("domain_not_allowed");
    expect(mcpError(field("url", "invalid"))).toBe("badUrl");
    expect(mcpError(field("secret_value", "invalid"))).toBe("badSecret");
    expect(mcpError(field("prefix", "invalid"))).toBe("badPrefix");
    expect(mcpError({ code: "internal" })).toBe("other");
  });
});
