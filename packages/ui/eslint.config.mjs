import nextCoreWebVitals from "eslint-config-next/core-web-vitals";
import nextTypescript from "eslint-config-next/typescript";

const config = [
  ...nextCoreWebVitals,
  ...nextTypescript,
  { ignores: ["node_modules/**"] },
  {
    settings: { next: { rootDir: "." } },
    rules: {
      // Raw HTML injection is never allowed (threat CFG-1).
      "react/no-danger": "error",
      "no-console": ["error", { allow: ["warn", "error"] }],
      // A shared library, not a Next.js app: there is no pages directory.
      "@next/next/no-html-link-for-pages": "off",
    },
  },
];

export default config;
