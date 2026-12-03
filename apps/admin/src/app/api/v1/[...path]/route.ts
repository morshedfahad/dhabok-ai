import { createApiProxy } from "@dhabok/ui/api-proxy";

/**
 * Same-origin proxy to the Rust API (ADR-011); see `@dhabok/ui/api-proxy`.
 * The admin site forwards only what it uses: sign-in, sessions and two-step
 * verification (`auth`), platform administration (`admin`), and the public
 * site settings and logos (`site`) for previews.
 */

export const dynamic = "force-dynamic";

const proxy = createApiProxy({ allow: (section) => ["auth", "admin", "site"].includes(section) });

export { proxy as GET, proxy as POST, proxy as PUT, proxy as PATCH, proxy as DELETE };
