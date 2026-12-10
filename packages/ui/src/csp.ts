/**
 * The Content Security Policy for the web and admin sites (release gate,
 * threat PLAT-5). Every page gets a fresh random nonce from the app's
 * `proxy.ts`; Next.js adds it to its own scripts, and only scripts carrying it
 * (or loaded by them) run. Everything else loads from the site itself.
 *
 * - Scripts: nonce + 'strict-dynamic'. Development adds 'unsafe-eval', which
 *   React needs there for error stacks (never in production).
 * - Style elements need the nonce too (the brand colours); inline style
 *   attributes are allowed, since charts and colour previews size and colour
 *   elements with them and attributes can't run code.
 * - Images, fonts and API calls: this site only (logos come from the API);
 *   images may also be `blob:` URLs the page made itself (pictures Kotha ko
 *   drew, a photo about to be sent).
 */

/** A fresh nonce: 16 random bytes, base64. */
export function makeNonce(): string {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  return btoa(String.fromCharCode(...bytes));
}

const NONCE = /^[A-Za-z0-9+/]{22}==$/;

const ORIGIN = /^https?:\/\/[a-z0-9.-]+(:\d{1,5})?$/;

/**
 * Who may show the page in a frame: nobody, or (for a business's chat box)
 * the sites it lists. Anything that isn't a plain origin is dropped.
 */
export function frameAncestors(origins: readonly string[] = []): string {
  const ok = origins.filter((o) => ORIGIN.test(o));
  return ok.length > 0 ? `frame-ancestors ${ok.join(" ")}` : "frame-ancestors 'none'";
}

/** The policy for one page. Throws if `nonce` is not one from `makeNonce`. */
export function contentSecurityPolicy(
  nonce: string,
  dev = false,
  embedOrigins: readonly string[] = [],
): string {
  if (!NONCE.test(nonce)) throw new Error("invalid CSP nonce");
  return [
    "default-src 'self'",
    `script-src 'self' 'nonce-${nonce}' 'strict-dynamic'${dev ? " 'unsafe-eval'" : ""}`,
    `style-src-elem 'self' 'nonce-${nonce}'`,
    "style-src-attr 'unsafe-inline'",
    "img-src 'self' blob:",
    "font-src 'self'",
    "connect-src 'self'",
    "object-src 'none'",
    "base-uri 'self'",
    "form-action 'self'",
    frameAncestors(embedOrigins),
    "frame-src 'none'",
    "worker-src 'self'",
    "manifest-src 'self'",
  ].join("; ");
}
