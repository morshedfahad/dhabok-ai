import { describe, expect, it } from "vitest";

import { rank, words } from "./suggest";

describe("suggest", () => {
  it("splits words in any script", () => {
    expect([...words("IELTS coaching, ঢাকা শহর!")]).toEqual(["ielts", "coaching", "ঢাকা", "শহর"]);
  });

  it("ranks by shared words and keeps order on ties", () => {
    const items = [
      { id: "a", text: "Software engineering" },
      { id: "b", text: "Marketing and campaigns" },
      { id: "c", text: "Education: courses and teaching" },
    ];
    const r = rank("We teach IELTS courses and market them online", items, (i) => i.text);
    expect(r.ranked.map((i) => i.id)).toEqual(["c", "b", "a"]);
    expect([...r.matched].sort()).toEqual(["b", "c"]);
    expect(rank("", items, (i) => i.text).ranked.map((i) => i.id)).toEqual(["a", "b", "c"]);
  });
});
