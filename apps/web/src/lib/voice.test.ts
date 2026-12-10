import { describe, expect, it } from "vitest";

import { encodeWav, voiceErrorKey, voiceLanguage } from "./voice";

describe("voice", () => {
  it("listens in the page's language", () => {
    expect(voiceLanguage("bn-BD")).toBe("bn");
    expect(voiceLanguage("en")).toBe("en");
  });

  it("writes 16 kHz mono 16-bit WAV", () => {
    const wav = new DataView(encodeWav(new Float32Array([0, 1, -1, 2])));
    const text = (at: number) =>
      String.fromCharCode(...[0, 1, 2, 3].map((i) => wav.getUint8(at + i)));
    expect(text(0)).toBe("RIFF");
    expect(text(8)).toBe("WAVE");
    expect(wav.getUint16(22, true)).toBe(1);
    expect(wav.getUint32(24, true)).toBe(16_000);
    expect(wav.getUint16(34, true)).toBe(16);
    expect(wav.getUint32(40, true)).toBe(8);
    expect(wav.getInt16(46, true)).toBe(0x7fff);
    expect(wav.getInt16(48, true)).toBe(-0x8000);
    // Out of range is clipped.
    expect(wav.getInt16(50, true)).toBe(0x7fff);
  });

  it("explains errors", () => {
    expect(voiceErrorKey({ code: "conflict", details: { reason: "voice_not_set_up" } })).toBe(
      "error.notSetUp",
    );
    expect(voiceErrorKey({ code: "insufficient_credits" })).toBe("error.credits");
    expect(voiceErrorKey({ code: "rate_limited" })).toBe("error.busy");
    expect(
      voiceErrorKey({ code: "service_unavailable", details: { reason: "rate_limited" } }),
    ).toBe("error.busy");
    expect(voiceErrorKey({ code: "service_unavailable" })).toBe("error.other");
  });
});
