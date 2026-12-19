/** Kotha ko live: helpers for the hands-free conversation. */

/** Audio both ways: 24 kHz, 16-bit, mono PCM. */
export const LIVE_RATE = 24_000;

/** What the server says (JSON messages). */
export type LiveEvent =
  | { type: "ready"; model: string; max_seconds: number }
  | { type: "listening" }
  | { type: "thinking" }
  | { type: "you"; text: string }
  | { type: "say"; delta: string }
  | { type: "action"; action: import("./kotha").KothaAction }
  | { type: "done" }
  | { type: "error"; reason: string }
  | { type: "ended"; reason: string };

/** The conversation's address on this site. */
export function liveUrl(
  location: { protocol: string; host: string },
  tenantId: string,
  options: { language?: string; model?: string; picture?: string },
): string {
  const query = new URLSearchParams();
  if (options.language && options.language !== "auto") query.set("language", options.language);
  if (options.model) query.set("model_id", options.model);
  if (options.picture) query.set("picture_model_id", options.picture);
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  const tail = query.size ? `?${query}` : "";
  return `${scheme}://${location.host}/api/v1/tenants/${encodeURIComponent(tenantId)}/kotha-ko/live${tail}`;
}

/**
 * Microphone samples (any rate) as 24 kHz 16-bit PCM, by averaging the
 * samples that fall in each output sample.
 */
export function toPcm16(input: Float32Array, inputRate: number): Int16Array<ArrayBuffer> {
  const ratio = inputRate / LIVE_RATE;
  const length = Math.floor(input.length / ratio);
  const out = new Int16Array(new ArrayBuffer(length * 2));
  for (let i = 0; i < length; i += 1) {
    const start = Math.floor(i * ratio);
    const end = Math.max(start + 1, Math.floor((i + 1) * ratio));
    let sum = 0;
    for (let j = start; j < end && j < input.length; j += 1) sum += input[j] ?? 0;
    const v = Math.max(-1, Math.min(1, sum / (end - start)));
    out[i] = v < 0 ? Math.round(v * 0x8000) : Math.round(v * 0x7fff);
  }
  return out;
}

/** 16-bit PCM (little-endian bytes) as samples between -1 and 1. */
export function fromPcm16(bytes: ArrayBuffer): Float32Array<ArrayBuffer> {
  const view = new DataView(bytes);
  const out = new Float32Array(new ArrayBuffer(Math.floor(bytes.byteLength / 2) * 4));
  for (let i = 0; i < out.length; i += 1) out[i] = view.getInt16(i * 2, true) / 0x8000;
  return out;
}

/** Largest picture of the camera or screen sent (the server takes 600,000). */
export const LOOK_MAX_CHARS = 590_000;
/** Longest side of a picture sent. */
export const LOOK_SIDE = 768;

/** A picture's size: at most [`LOOK_SIDE`] on its longest side. */
export function lookSize(width: number, height: number): { width: number; height: number } {
  const scale = Math.min(1, LOOK_SIDE / Math.max(width, height, 1));
  return { width: Math.round(width * scale), height: Math.round(height * scale) };
}

/** Why a live conversation ended or couldn't start, as a message key (`kotha.live.end.*`). */
export function liveEndKey(reason: string): string {
  switch (reason) {
    case "stopped":
    case "time_up":
    case "idle":
    case "no_credits":
    case "key_rejected":
    case "deployment_not_found":
    case "rate_limited":
      return reason;
    default:
      return "failed";
  }
}
