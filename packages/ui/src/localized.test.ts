import { describe, expect, it } from "vitest";

import { pickText } from "./localized";

describe("pickText", () => {
  it("prefers the language, then the default, then English, then anything", () => {
    const text = { en: "Agents", "bn-BD": "এজেন্ট" };
    expect(pickText(text, "bn-BD")).toBe("এজেন্ট");
    expect(pickText(text, "hi", "bn-BD")).toBe("এজেন্ট");
    expect(pickText(text, "hi", "fr")).toBe("Agents");
    expect(pickText({ "bn-BD": "দূত" }, "en")).toBe("দূত");
    expect(pickText(undefined, "en")).toBe("");
  });
});
