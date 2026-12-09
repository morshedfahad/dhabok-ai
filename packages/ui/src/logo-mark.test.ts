import { describe, expect, it } from "vitest";

import { MARK_COLORS, markDataUri, markSvg } from "./logo-mark";

describe("markSvg", () => {
  it("draws the rounded tile in brand colours by default", () => {
    const svg = markSvg();
    expect(svg).toContain('rx="15"');
    expect(svg).toContain(`fill="${MARK_COLORS.tile}"`);
    expect(svg.match(new RegExp(MARK_COLORS.accent, "g"))).toHaveLength(2);
  });

  it("keeps a maskable icon's figure in the safe centre", () => {
    const svg = markSvg({ shape: "square", scale: 0.8 });
    expect(svg).not.toContain("rx=");
    expect(svg).toContain('transform="translate(6.4 6.4) scale(0.8)"');
  });

  it("stays plain ASCII, as icon renderers and base64 need", () => {
    expect(markSvg()).toMatch(/^[\x20-\x7e]+$/);
    expect(atob(markDataUri().split(",")[1] ?? "")).toBe(markSvg());
  });
});
