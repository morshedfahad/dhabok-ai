/**
 * Voice in the browser: record what the person says as the 16 kHz mono WAV
 * the API takes, and play answers read aloud. Audio is played through Web
 * Audio, so the page's security policy needs no media exceptions.
 */

/** Longest recording, in seconds (the API's limit). */
export const MAX_SECONDS = 30;
export const SAMPLE_RATE = 16_000;

/** The language to listen for or speak: `bn` for Bangla pages, else `en`. */
export function voiceLanguage(locale: string): "bn" | "en" {
  return locale.toLowerCase().startsWith("bn") ? "bn" : "en";
}

/** 16-bit PCM WAV of mono `samples` (-1…1) at `rate`. */
export function encodeWav(samples: Float32Array, rate = SAMPLE_RATE): ArrayBuffer {
  const buffer = new ArrayBuffer(44 + samples.length * 2);
  const view = new DataView(buffer);
  const text = (at: number, s: string) => {
    for (let i = 0; i < s.length; i++) view.setUint8(at + i, s.charCodeAt(i));
  };
  text(0, "RIFF");
  view.setUint32(4, 36 + samples.length * 2, true);
  text(8, "WAVE");
  text(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, rate, true);
  view.setUint32(28, rate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  text(36, "data");
  view.setUint32(40, samples.length * 2, true);
  for (let i = 0; i < samples.length; i++) {
    const s = Math.max(-1, Math.min(1, samples[i] ?? 0));
    view.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }
  return buffer;
}

/** Any recording the browser made, as 16 kHz mono WAV, cut to 30 seconds. */
export async function toWav(recording: Blob): Promise<Blob> {
  const ctx = new AudioContext();
  let decoded: AudioBuffer;
  try {
    decoded = await ctx.decodeAudioData(await recording.arrayBuffer());
  } finally {
    void ctx.close();
  }
  const seconds = Math.min(decoded.duration, MAX_SECONDS);
  const length = Math.max(1, Math.floor(seconds * SAMPLE_RATE));
  const offline = new OfflineAudioContext(1, length, SAMPLE_RATE);
  const source = offline.createBufferSource();
  source.buffer = decoded;
  source.connect(offline.destination);
  source.start();
  const rendered = await offline.startRendering();
  return new Blob([encodeWav(rendered.getChannelData(0))], { type: "audio/wav" });
}

/** Message keys for what went wrong (in the `voice` messages). */
export type VoiceErrorKey =
  | "error.mic"
  | "error.unsupported"
  | "error.notSetUp"
  | "error.credits"
  | "error.busy"
  | "error.other";

/** The message for an API error from a voice call. */
export function voiceErrorKey(error: {
  code: string;
  details?: Record<string, unknown> | null | undefined;
}): VoiceErrorKey {
  const reason = error.details?.reason;
  if (error.code === "conflict" && reason === "voice_not_set_up") return "error.notSetUp";
  if (error.code === "insufficient_credits") return "error.credits";
  if (error.code === "rate_limited" || reason === "rate_limited") return "error.busy";
  return "error.other";
}

function csrf(): string | null {
  for (const part of document.cookie.split(";")) {
    const [key, ...rest] = part.trim().split("=");
    if (key === "dhabok_csrf") return decodeURIComponent(rest.join("="));
  }
  return null;
}

/** The answer read aloud, as audio bytes; or the error key. */
export async function fetchSpeech(
  tenantId: string,
  text: string,
  /** A speaking model to use instead of the default. */
  modelId?: string,
): Promise<{ audio: ArrayBuffer } | { error: VoiceErrorKey }> {
  const headers: Record<string, string> = { "content-type": "application/json" };
  const token = csrf();
  if (token) headers["x-csrf-token"] = token;
  let res: Response;
  try {
    res = await fetch(`/api/v1/tenants/${tenantId}/voice/speak`, {
      method: "POST",
      headers,
      body: JSON.stringify(modelId ? { text, model_id: modelId } : { text }),
      credentials: "same-origin",
      cache: "no-store",
    });
  } catch {
    return { error: "error.other" };
  }
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as {
      error?: { code?: string; details?: Record<string, unknown> };
    } | null;
    return {
      error: voiceErrorKey({ code: body?.error?.code ?? "unknown", details: body?.error?.details }),
    };
  }
  return { audio: await res.arrayBuffer() };
}

let shared: AudioContext | null = null;

/** The page's audio output. Call it first from a click, so browsers allow sound. */
export function audioOutput(): AudioContext {
  shared ??= new AudioContext();
  if (shared.state === "suspended") void shared.resume();
  return shared;
}

/** Plays audio bytes; resolves when it ends. Returns a function that stops it. */
export async function play(audio: ArrayBuffer): Promise<{ done: Promise<void>; stop: () => void }> {
  const ctx = audioOutput();
  const buffer = await ctx.decodeAudioData(audio);
  const source = ctx.createBufferSource();
  source.buffer = buffer;
  source.connect(ctx.destination);
  const done = new Promise<void>((resolve) => {
    source.onended = () => resolve();
  });
  source.start();
  return {
    done,
    stop: () => {
      try {
        source.stop();
      } catch {
        // Already stopped.
      }
    },
  };
}
