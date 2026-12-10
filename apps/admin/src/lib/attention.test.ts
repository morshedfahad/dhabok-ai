import { describe, expect, it } from "vitest";

import { attentionItems, searchSections } from "./attention";

describe("needs attention", () => {
  it("lists only what was loaded and is wrong", () => {
    expect(attentionItems({})).toEqual([]);
    expect(
      attentionItems({
        openSupport: 2,
        alertsLastDay: 0,
        payments: [{ enabled: true, sandbox: true }],
        models: [{ enabled: true, provider_enabled: false }],
      }).map((i) => i.key),
    ).toEqual(["support", "noModels", "testPayments"]);
    expect(attentionItems({ payments: [{ enabled: false, sandbox: false }] })[0]?.key).toBe(
      "noPayments",
    );
  });
});

describe("settings search", () => {
  const items = [
    { label: "Branding", keywords: "logo colours favicon" },
    { label: "Emails", keywords: "templates smtp sender" },
  ];
  it("matches every word in the name or keywords", () => {
    expect(searchSections(items, "LOGO")).toEqual([items[0]]);
    expect(searchSections(items, "smtp sender")).toEqual([items[1]]);
    expect(searchSections(items, "logo smtp")).toEqual([]);
    expect(searchSections(items, "  ")).toEqual([]);
  });
});
