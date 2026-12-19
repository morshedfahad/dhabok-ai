/** Kotha ko (কথা কও): helpers for the voice assistant page. */

export interface KothaModel {
  id: string;
  name: string;
  is_default: boolean;
}

export interface KothaStatus {
  models: {
    chat: KothaModel[];
    listen: KothaModel[];
    speak: KothaModel[];
    image: KothaModel[];
    live?: KothaModel[];
  };
  listen: boolean;
  speak: boolean;
  pictures: boolean;
  /** Live, hands-free conversation works. */
  live?: boolean;
  live_max_seconds?: number;
  can_start_goals: boolean;
  markets: string[];
  max_seconds: number;
}

export interface KothaAction {
  kind: "goal" | "page" | "picture" | "alert" | "social";
  title: string;
  href?: string;
  /** `data:image/png;base64,…` (pictures only; not kept after a reload). */
  image?: string;
}

export interface KothaReply {
  reply: string;
  actions: KothaAction[];
  model_name: string;
}

/** One turn as the page keeps it. */
export interface Turn {
  id: string;
  role: "user" | "assistant";
  text: string;
  actions?: KothaAction[];
  /** The person attached a photo to this turn. */
  photo?: boolean;
}

export type KothaLanguage = "auto" | "bn" | "en";

/** The person's choices, kept in this browser. Empty model ids: the default. */
export interface KothaSettings {
  language: KothaLanguage;
  chat: string;
  listen: string;
  speak: string;
  image: string;
  /** The live (realtime) model. */
  live?: string;
  readAloud: boolean;
}

export const DEFAULT_SETTINGS: KothaSettings = {
  language: "auto",
  chat: "",
  listen: "",
  speak: "",
  image: "",
  readAloud: true,
};

/** Most turns kept in this browser. */
export const KEEP_TURNS = 40;
/** Most turns sent with a message. */
export const SEND_TURNS = 20;

/** Turns to keep: the last [`KEEP_TURNS`], without pictures (too big to keep). */
export function forKeeping(turns: readonly Turn[]): Turn[] {
  return turns.slice(-KEEP_TURNS).map((t) =>
    t.actions
      ? {
          ...t,
          actions: t.actions.map((a) => ({
            kind: a.kind,
            title: a.title,
            ...(a.href ? { href: a.href } : {}),
          })),
        }
      : t,
  );
}

/** The conversation for the API: the last [`SEND_TURNS`] turns with text. */
export function forSending(turns: readonly Turn[]): { role: string; text: string }[] {
  return turns
    .filter((t) => t.text.trim() !== "" || t.photo)
    .slice(-SEND_TURNS)
    .map((t) => ({ role: t.role, text: t.text }));
}

/** A saved model id if it is still offered; otherwise "" (the default). */
export function pickModel(models: readonly KothaModel[], saved: string): string {
  return models.some((m) => m.id === saved) ? saved : "";
}

/** Reads saved settings, ignoring anything unexpected. */
export function readSettings(raw: string | null): KothaSettings {
  if (!raw) return DEFAULT_SETTINGS;
  try {
    const v = JSON.parse(raw) as Partial<KothaSettings>;
    const text = (x: unknown) => (typeof x === "string" && x.length <= 64 ? x : "");
    return {
      language: v.language === "bn" || v.language === "en" ? v.language : "auto",
      chat: text(v.chat),
      listen: text(v.listen),
      speak: text(v.speak),
      image: text(v.image),
      readAloud: v.readAloud !== false,
    };
  } catch {
    return DEFAULT_SETTINGS;
  }
}

/** Reads saved turns, ignoring anything unexpected. */
export function readTurns(raw: string | null): Turn[] {
  if (!raw) return [];
  try {
    const v = JSON.parse(raw) as unknown;
    if (!Array.isArray(v)) return [];
    return v
      .filter(
        (t): t is Turn =>
          typeof t === "object" &&
          t !== null &&
          typeof (t as Turn).id === "string" &&
          ((t as Turn).role === "user" || (t as Turn).role === "assistant") &&
          typeof (t as Turn).text === "string",
      )
      .slice(-KEEP_TURNS);
  } catch {
    return [];
  }
}

/** Loudness of a slice of audio samples (0…1). */
export function loudness(samples: Float32Array): number {
  if (samples.length === 0) return 0;
  let sum = 0;
  for (const s of samples) sum += s * s;
  return Math.sqrt(sum / samples.length);
}

/** Listening ends after this much quiet once speech was heard. */
export const QUIET_TICKS = 12;
/** Gives up after this much quiet when nothing was said. */
export const NOTHING_TICKS = 80;
/** Louder than this counts as speech. */
export const SPEECH_LEVEL = 0.02;

export interface Listening {
  heard: boolean;
  quiet: number;
}

/**
 * One tick (100 ms) of listening: whether speech was heard yet and how long
 * it has been quiet. `stop` is true when the person finished speaking or
 * never started.
 */
export function listenTick(state: Listening, level: number): Listening & { stop: boolean } {
  const speaking = level >= SPEECH_LEVEL;
  const heard = state.heard || speaking;
  const quiet = speaking ? 0 : state.quiet + 1;
  const stop = heard ? quiet >= QUIET_TICKS : quiet >= NOTHING_TICKS;
  return { heard, quiet, stop };
}

/** The API error's message key. */
export function kothaErrorKey(error: {
  code: string;
  details?: Record<string, unknown> | null | undefined;
}): "notSetUp" | "credits" | "busy" | "photo" | "failed" {
  const reason = error.details?.reason;
  if (error.code === "conflict" && reason === "assistant_not_set_up") return "notSetUp";
  if (error.code === "insufficient_credits") return "credits";
  if (error.code === "rate_limited" || reason === "rate_limited") return "busy";
  if (error.code === "validation_failed") return "photo";
  return "failed";
}

/** A `data:` URL as a `blob:` URL the page may show (the policy allows only these). */
export function blobUrl(dataUrl: string): string | null {
  const match = /^data:(image\/(?:png|jpeg|webp));base64,(.+)$/.exec(dataUrl);
  if (!match?.[1] || !match[2]) return null;
  try {
    const bytes = Uint8Array.from(atob(match[2]), (c) => c.charCodeAt(0));
    return URL.createObjectURL(new Blob([bytes], { type: match[1] }));
  } catch {
    return null;
  }
}
