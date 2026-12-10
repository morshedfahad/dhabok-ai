import path from "node:path";
import type { NextConfig } from "next";
import createNextIntlPlugin from "next-intl/plugin";

const withNextIntl = createNextIntlPlugin("./src/i18n/request.ts");

// Security headers (threat PLAT-5). The Content Security Policy is set per
// page in src/proxy.ts, because it carries a fresh nonce.
const securityHeaders = [
  { key: "X-Content-Type-Options", value: "nosniff" },
  { key: "X-Frame-Options", value: "DENY" },
  { key: "Referrer-Policy", value: "strict-origin-when-cross-origin" },
  { key: "Permissions-Policy", value: "camera=(), microphone=(self), geolocation=()" },
  { key: "Cross-Origin-Opener-Policy", value: "same-origin" },
  { key: "Cross-Origin-Resource-Policy", value: "same-origin" },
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
    // A chat box page may be framed by its business's sites (the policy's
    // frame-ancestors, set in src/proxy.ts, decides which), and the loader
    // script is fetched by those sites.
    const framed = securityHeaders.filter((h) => h.key !== "X-Frame-Options");
    const shared = securityHeaders
      .filter((h) => h.key !== "X-Frame-Options" && h.key !== "Cross-Origin-Resource-Policy")
      .concat({ key: "Cross-Origin-Resource-Policy", value: "cross-origin" });
    return [
      { source: "/((?!api/|embed/|widget\\.js).*)", headers: securityHeaders },
      { source: "/embed/:path*", headers: framed },
      { source: "/widget.js", headers: shared },
    ];
  },
};

export default withNextIntl(config);
