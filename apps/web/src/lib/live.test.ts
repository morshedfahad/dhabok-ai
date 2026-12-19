import { describe, expect, it } from "vitest";

import { LIVE_RATE, fromPcm16, liveEndKey, liveUrl, lookSize, toPcm16 } from "./live";

describe("live", () => {
  it("builds the address on this site", () => {
    expect(liveUrl({ protocol: "https:", host: "dhabok.example" }, "t1", { language: "bn" })).toBe(
      "wss://dhabok.example/api/v1/tenants/t1/kotha-ko/live?language=bn",
    );
    expect(liveUrl({ protocol: "http:", host: "localhost:6080" }, "t1", { language: "auto" })).toBe(
      "ws://localhost:6080/api/v1/tenants/t1/kotha-ko/live",
    );
  });

  it("converts audio both ways", () => {
    const input = new Float32Array(48_000).fill(0.5);
    const pcm = toPcm16(input, 48_000);
    expect(pcm.length).toBe(LIVE_RATE);
    expect(pcm[0]).toBe(Math.round(0.5 * 0x7fff));
    const back = fromPcm16(pcm.buffer as ArrayBuffer);
    expect(back.length).toBe(LIVE_RATE);
    expect(back[0]).toBeCloseTo(0.5, 3);
    expect(toPcm16(new Float32Array([-2]), LIVE_RATE)[0]).toBe(-0x8000);
  });

  it("keeps pictures small", () => {
    expect(lookSize(1920, 1080)).toEqual({ width: 768, height: 432 });
    expect(lookSize(640, 480)).toEqual({ width: 640, height: 480 });
  });

  it("explains endings", () => {
    expect(liveEndKey("no_credits")).toBe("no_credits");
    expect(liveEndKey("model_closed")).toBe("failed");
  });
});
