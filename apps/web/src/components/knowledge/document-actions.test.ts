import { describe, expect, it } from "vitest";

import { extensionOf, precheck } from "./document-actions";

const rules = { file_types: ["pdf", "md"], max_file_mb: 1, storage_mb_per_org: 10 };

describe("upload pre-check", () => {
  it("reads extensions in any case", () => {
    expect(extensionOf("Policy.PDF")).toBe("pdf");
    expect(extensionOf("archive.tar.md")).toBe("md");
    expect(extensionOf("README")).toBe("");
    expect(extensionOf(".env")).toBe("");
  });

  it("refuses kinds and sizes the rules don't allow", () => {
    expect(precheck({ name: "a.pdf", size: 1024 }, rules)).toBeNull();
    expect(precheck({ name: "a.docx", size: 1024 }, rules)).toBe("type_not_allowed");
    expect(precheck({ name: "a.md", size: 2 * 1024 * 1024 }, rules)).toBe("too_large");
  });
});
