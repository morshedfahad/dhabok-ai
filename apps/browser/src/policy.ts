/**
 * What the browser may load. Pages and frames must be on the platform's
 * allowed domains; everything (pages, scripts, data) must come from public
 * internet addresses, never private networks.
 */

import { isIP } from "node:net";

/** Whether `host` is one of `domains` or below one of them. */
export function hostAllowed(host: string, domains: readonly string[]): boolean {
  const h = host.toLowerCase().replace(/\.$/, "");
  return domains.some((raw) => {
    const d = raw.trim().toLowerCase().replace(/\.$/, "");
    return d !== "" && (h === d || h.endsWith(`.${d}`));
  });
}

function v4Public(ip: string): boolean {
  const o = ip.split(".").map(Number);
  if (o.length !== 4 || o.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) return false;
  const [a = 0, b = 0, c = 0] = o;
  return !(
    a === 0 ||
    a === 10 ||
    a === 127 ||
    a >= 224 ||
    (a === 100 && b >= 64 && b <= 127) ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 192 && b === 0 && c === 0) ||
    (a === 192 && b === 0 && c === 2) ||
    (a === 198 && (b === 18 || b === 19)) ||
    (a === 198 && b === 51 && c === 100) ||
    (a === 203 && b === 0 && c === 113)
  );
}

/** Whether an IP address is on the public internet. */
export function isPublicAddress(ip: string): boolean {
  const kind = isIP(ip);
  if (kind === 4) return v4Public(ip);
  if (kind !== 6) return false;
  const lower = ip.toLowerCase();
  const mapped = /^::ffff:(\d+\.\d+\.\d+\.\d+)$/.exec(lower);
  if (mapped?.[1]) return v4Public(mapped[1]);
  if (lower === "::" || lower === "::1") return false;
  const first = Number.parseInt(lower.split(":")[0] || "0", 16);
  return !(
    (first & 0xfe00) === 0xfc00 || // unique local
    (first & 0xffc0) === 0xfe80 || // link-local
    (first & 0xff00) === 0xff00 || // multicast
    lower.startsWith("2001:db8:") || // documentation
    lower.startsWith("64:ff9b:") || // NAT64
    first === 0
  );
}

/** Why a page address is refused, or `null` when it may be opened. */
export function checkPageUrl(
  raw: string,
  allowed: readonly string[],
): "invalid_address" | "domain_not_allowed" | null {
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    return "invalid_address";
  }
  if (url.protocol !== "https:" || url.username || url.password) return "invalid_address";
  const host = url.hostname.replace(/^\[|\]$/g, "");
  if (isIP(host)) return "invalid_address";
  return hostAllowed(host, allowed) ? null : "domain_not_allowed";
}

/** At most `max` characters, and whether it was cut. */
export function clampText(text: string, max: number): { text: string; truncated: boolean } {
  const chars = Array.from(text.replace(/\n{3,}/g, "\n\n").trim());
  return chars.length > max
    ? { text: chars.slice(0, max).join(""), truncated: true }
    : { text: chars.join(""), truncated: false };
}

export interface ReadRequest {
  url: string;
  allowedDomains: string[];
  timeoutMs: number;
  maxChars: number;
}

/** Checks a `/read` request body. */
export function parseReadRequest(body: unknown): ReadRequest | null {
  if (typeof body !== "object" || body === null) return null;
  const b = body as Record<string, unknown>;
  const domains = b.allowed_domains;
  if (
    typeof b.url !== "string" ||
    b.url.length > 2000 ||
    !Array.isArray(domains) ||
    domains.length > 200 ||
    !domains.every((d) => typeof d === "string" && d.length <= 253)
  ) {
    return null;
  }
  const timeoutMs = Number(b.timeout_ms);
  const maxChars = Number(b.max_chars);
  if (!Number.isInteger(timeoutMs) || timeoutMs < 1000 || timeoutMs > 60_000) return null;
  if (!Number.isInteger(maxChars) || maxChars < 1 || maxChars > 1024 * 1024) return null;
  return { url: b.url, allowedDomains: domains as string[], timeoutMs, maxChars };
}

/** What a step does on the page. */
export const ACTIONS = ["click", "fill", "select", "check", "uncheck", "press", "wait"] as const;
export type Action = (typeof ACTIONS)[number];

/** One step: an action on an element found by its label, text or selector. */
export interface Step {
  action: Action;
  /** Visible label, button or link text, placeholder, or `css:<selector>`. */
  target: string;
  value: string;
}

export interface ActRequest extends ReadRequest {
  steps: Step[];
}

/** The most steps in one call. */
export const MAX_STEPS = 20;

/** Keys `press` may send. */
const KEYS = new Set(["Enter", "Tab", "Escape", "ArrowDown", "ArrowUp", "Space", "Backspace"]);

function parseStep(raw: unknown): Step | null {
  if (typeof raw !== "object" || raw === null) return null;
  const s = raw as Record<string, unknown>;
  const action = s.action;
  if (typeof action !== "string" || !(ACTIONS as readonly string[]).includes(action)) return null;
  const target = typeof s.target === "string" ? s.target.trim() : "";
  const value = typeof s.value === "string" ? s.value : "";
  if (target.length > 300 || value.length > 2000) return null;
  const a = action as Action;
  if (a === "press") {
    if (!KEYS.has(value)) return null;
  } else if (a === "wait") {
    const ms = Number(value || "1000");
    if (!Number.isInteger(ms) || ms < 0 || ms > 5000) return null;
  } else if (target === "") {
    return null;
  }
  if ((a === "fill" || a === "select") && s.value === undefined) return null;
  return { action: a, target, value };
}

/** Checks an `/act` request body. */
export function parseActRequest(body: unknown): ActRequest | null {
  const base = parseReadRequest(body);
  if (!base) return null;
  const steps = (body as Record<string, unknown>).steps;
  if (!Array.isArray(steps) || steps.length === 0 || steps.length > MAX_STEPS) return null;
  const parsed = steps.map(parseStep);
  if (parsed.some((s) => s === null)) return null;
  return { ...base, steps: parsed as Step[] };
}
