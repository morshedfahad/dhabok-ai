import { createApiProxy } from "@dhabok/ui/api-proxy";

/**
 * Same-origin proxy to the Rust API (ADR-011); see `@dhabok/ui/api-proxy`.
 * The customer site never forwards `/api/v1/admin/*`: platform administration
 * is reachable only through the admin site, which has its own host and
 * session cookie.
 */

export const dynamic = "force-dynamic";

const proxy = createApiProxy({ allow: (section) => section !== "admin" });

export { proxy as GET, proxy as POST, proxy as PUT, proxy as PATCH, proxy as DELETE };
