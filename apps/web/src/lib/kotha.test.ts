import { describe, expect, it } from "vitest";

import {
  DEFAULT_SETTINGS,
  KEEP_TURNS,
  NOTHING_TICKS,
  QUIET_TICKS,
  forKeeping,
  forSending,
  kothaErrorKey,
  listenTick,
  loudness,
  pickModel,
  readSettings,
  readTurns,
  type Listening,
  type Turn,
} from "./kotha";

const turn = (i: number, role: Turn["role"] = "user"): Turn => ({
  id: `t${i}`,
  role,
  text: `${i}`,
});

describe("kotha", () => {
  it("keeps turns without pictures", () => {
    const many = Array.from({ length: 50 }, (_, i) => turn(i));
    expect(forKeeping(many)).toHaveLength(KEEP_TURNS);
    const kept = forKeeping([
      { ...turn(1, "assistant"), actions: [{ kind: "picture", title: "boat", image: "data:x" }] },
    ]);
    expect(kept[0]?.actions?.[0]).toEqual({ kind: "picture", title: "boat" });
  });

  it("sends the last turns", () => {
    const many = Array.from({ length: 30 }, (_, i) => turn(i));
    const sent = forSending([...many, { id: "e", role: "user", text: " " }]);
    expect(sent).toHaveLength(20);
    expect(sent.at(-1)).toEqual({ role: "user", text: "29" });
  });

  it("forgets models that are gone", () => {
    const models = [{ id: "a", name: "A", is_default: true }];
    expect(pickModel(models, "a")).toBe("a");
    expect(pickModel(models, "b")).toBe("");
  });

  it("reads saved settings and turns safely", () => {
    expect(readSettings(null)).toEqual(DEFAULT_SETTINGS);
    expect(readSettings("{bad")).toEqual(DEFAULT_SETTINGS);
    expect(readSettings('{"language":"bn","readAloud":false,"chat":1}')).toEqual({
      ...DEFAULT_SETTINGS,
      language: "bn",
      readAloud: false,
    });
    expect(readTurns('[{"id":"a","role":"user","text":"hi"},{"id":2}]')).toHaveLength(1);
    expect(readTurns('"x"')).toEqual([]);
  });

  it("hears when the person stops speaking", () => {
    let s: Listening = { heard: false, quiet: 0 };
    s = listenTick(s, 0.2);
    expect(s.heard).toBe(true);
    let stop = false;
    for (let i = 0; i < QUIET_TICKS; i += 1) {
      const next = listenTick(s, 0.001);
      s = next;
      stop = next.stop;
    }
    expect(stop).toBe(true);
    let silent: Listening & { stop: boolean } = {
      heard: false,
      quiet: NOTHING_TICKS - 1,
      stop: false,
    };
    silent = listenTick(silent, 0);
    expect(silent.stop).toBe(true);
  });

  it("measures loudness", () => {
    expect(loudness(new Float32Array([0.5, -0.5]))).toBeCloseTo(0.5);
    expect(loudness(new Float32Array())).toBe(0);
  });

  it("names errors", () => {
    expect(kothaErrorKey({ code: "conflict", details: { reason: "assistant_not_set_up" } })).toBe(
      "notSetUp",
    );
    expect(kothaErrorKey({ code: "insufficient_credits" })).toBe("credits");
    expect(
      kothaErrorKey({ code: "service_unavailable", details: { reason: "rate_limited" } }),
    ).toBe("busy");
    expect(kothaErrorKey({ code: "internal" })).toBe("failed");
  });
});
