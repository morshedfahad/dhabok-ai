import path from "node:path";
import type { NextConfig } from "next";
import createNextIntlPlugin from "next-intl/plugin";

const withNextIntl = createNextIntlPlugin("./src/i18n/request.ts");

// Baseline security headers (threat PLAT-5). A nonce-based script CSP is
// added with authentication in Phase 2 and tightened in Phase 19.
const securityHeaders = [
  { key: "X-Content-Type-Options", value: "nosniff" },
  { key: "X-Frame-Options", value: "DENY" },
  { key: "Referrer-Policy", value: "strict-origin-when-cross-origin" },
  { key: "Permissions-Policy", value: "camera=(), microphone=(), geolocation=()" },
  {
    key: "Content-Security-Policy",
    value: "frame-ancestors 'none'; object-src 'none'; base-uri 'self'; form-action 'self'",
  },
];

const config: NextConfig = {
  output: "standalone",
  // The repository root, so the standalone build traces workspace files.
  outputFileTracingRoot: path.join(import.meta.dirname, "../.."),
  // Shared components and helpers are TypeScript source in packages/ui.
  transpilePackages: ["@dhabok/ui"],
  poweredByHeader: false,
  reactStrictMode: true,
  async headers() {
    // API responses (/api/…) keep the API's own, stricter headers, which the
    // proxy passes on; these would replace them.
    return [{ source: "/((?!api/).*)", headers: securityHeaders }];
  },
};

export default withNextIntl(config);
