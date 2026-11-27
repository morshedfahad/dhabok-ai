/**
 * Whether a cookie set on this request should carry the `Secure` flag.
 *
 * Browsers drop `Secure` cookies sent over plain HTTP, except on localhost.
 * So the flag must follow the connection the visitor actually used, not the
 * build mode: a production build served at http://<ip>:6080 would otherwise
 * lose every preference on reload.
 *
 * Dhabok's Nginx edge always overwrites `X-Forwarded-Proto` with the real
 * scheme. Without the edge (local `next dev`), the header is absent and the
 * cookie is not marked Secure. The header can only add the flag, never
 * expose anything, so trusting it is safe.
 */
export function isSecureRequest(forwardedProto: string | null): boolean {
  const first = forwardedProto?.split(",")[0]?.trim().toLowerCase();
  return first === "https";
}
