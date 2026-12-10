/** Social media: shapes from the API and small helpers for the Social page. */

export interface SocialRights {
  read: boolean;
  post: boolean;
  publish: boolean;
}

export interface SocialAccount {
  id: string;
  platform: string;
  name: string;
  status: "ok" | "reconnect";
  auto_post: boolean;
  /** The chat box that answers its messages. */
  chat_widget_id: string | null;
  connected_by_name: string | null;
  created_at: string;
}

export interface ChatBox {
  id: string;
  name: string;
}

/** WhatsApp takes messages only; the others can be posted to. */
export function canPost(platform: string): boolean {
  return platform !== "whatsapp";
}

/** Platforms whose messages can come into the inbox. */
export function canMessage(platform: string): boolean {
  return platform === "facebook" || platform === "instagram" || platform === "whatsapp";
}

export interface ModelChoice {
  id: string;
  name: string;
}

export interface SocialPageData {
  rights: SocialRights;
  accounts: SocialAccount[];
  chat_boxes: ChatBox[];
  waiting_posts: number;
  waiting_replies: number;
  meta_available: boolean;
  linkedin_available: boolean;
  x_available: boolean;
  youtube_available: boolean;
  tiktok_available: boolean;
  writing_models: ModelChoice[];
  picture_models: ModelChoice[];
}

export type PostStatus =
  "pending" | "approved" | "publishing" | "published" | "failed" | "declined" | "cancelled";

export interface SocialPost {
  id: string;
  account_id: string;
  platform: string;
  account_name: string;
  body: string;
  media_id: string | null;
  /** `image/png`, `image/jpeg` or `video/mp4`. */
  media_type: string | null;
  status: PostStatus;
  scheduled_at: string | null;
  source: string;
  created_by_name: string | null;
  created_by: string | null;
  decided_by_name: string | null;
  published_at: string | null;
  external_url: string | null;
  error_code: string | null;
  likes: number;
  comments: number;
  shares: number;
  created_at: string;
}

export interface SocialComment {
  id: string;
  post_id: string;
  platform: string;
  account_name: string;
  post_excerpt: string;
  author: string;
  body: string;
  posted_at: string | null;
  reply_status: "none" | "pending" | "sent" | "failed" | "declined";
  reply_body: string | null;
  reply_error: string | null;
  replied_at: string | null;
  created_at: string;
}

export const TABS = ["posts", "approvals", "comments", "accounts"] as const;
export type SocialTab = (typeof TABS)[number];

/** The tab asked for, or posts. */
export function pickTab(raw: string): SocialTab {
  return (TABS as readonly string[]).includes(raw) ? (raw as SocialTab) : "posts";
}

const MAX_TEXT: Record<string, number> = {
  facebook: 63_206,
  instagram: 2_200,
  tiktok: 2_200,
  linkedin: 3_000,
  x: 280,
  youtube: 5_000,
};

/** The longest text every chosen platform accepts. */
export function textLimit(platforms: readonly string[]): number {
  return platforms.reduce((min, p) => Math.min(min, MAX_TEXT[p] ?? 2_000), 63_206);
}

/** Platforms that take a video (YouTube needs one). */
export function takesVideo(platform: string): boolean {
  return platform === "youtube" || platform === "tiktok";
}

/**
 * What's wrong with the file for the chosen platforms: YouTube needs a
 * video, and only YouTube and TikTok take one. `null` when it fits.
 */
export function mediaProblem(
  platforms: readonly string[],
  kind: string | null,
): "videoRequired" | "videoNotHere" | null {
  const video = kind?.startsWith("video/") ?? false;
  if (video && platforms.some((p) => !takesVideo(p))) return "videoNotHere";
  if (platforms.includes("youtube") && kind && !video) return "videoRequired";
  return null;
}

/** Platforms that can't post text alone. */
export function needsPicture(platforms: readonly string[]): boolean {
  return platforms.some((p) => !["facebook", "linkedin", "x"].includes(p));
}

/** Can this post still be changed or stopped? */
export function isOpen(status: PostStatus): boolean {
  return status === "pending" || status === "approved" || status === "failed";
}

/** A `datetime-local` value (the person's own time) as RFC 3339, or null. */
export function localToIso(value: string): string | null {
  if (!value) return null;
  const d = new Date(value);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

/** The earliest time the scheduler accepts, as a `datetime-local` value. */
export function minLocal(now: Date = new Date()): string {
  const d = new Date(now.getTime() + 5 * 60_000 - now.getTimezoneOffset() * 60_000);
  return d.toISOString().slice(0, 16);
}

/** Error codes the Social page explains itself (`social.errors.*`). */
const KNOWN_ERRORS = [
  "body_required",
  "body_too_long",
  "media_id_required",
  "media_id_video_required",
  "media_id_video_not_here",
  "scheduled_at_invalid",
  "account_ids_invalid",
  "file_not_a_picture",
  "file_too_large",
  "brief_invalid",
  "description_invalid",
] as const;
export type KnownError = (typeof KNOWN_ERRORS)[number];

/** The first field error the page has its own words for. */
export function knownError(details: unknown): KnownError | null {
  const fields = (details as { fields?: { field?: string; code?: string }[] } | null)?.fields;
  for (const f of fields ?? []) {
    const key = `${f.field}_${f.code}`;
    const hit = KNOWN_ERRORS.find((k) => k === key);
    if (hit) return hit;
  }
  return null;
}

const REASONS = [
  "meta_not_configured",
  "app_not_configured",
  "writing_not_set_up",
  "pictures_not_set_up",
  "post_gone_out",
  "post_not_waiting",
  "already_replied",
  "reply_not_waiting",
] as const;
export type KnownReason = (typeof REASONS)[number];

/** A conflict reason the page explains itself. */
export function knownReason(details: unknown): KnownReason | null {
  const reason = (details as { reason?: string } | null | undefined)?.reason;
  return REASONS.find((r) => r === reason) ?? null;
}
