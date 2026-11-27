import { defineConfig, devices } from "@playwright/test";

/**
 * End-to-end tests for the responsive shell. They run against a production
 * build of the web app, which talks to a running API (the Compose stack).
 * Set E2E_BASE_URL to test an already running web server instead.
 */
const port = 3011;
const external = process.env.E2E_BASE_URL;

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: true,
  forbidOnly: Boolean(process.env.CI),
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["github"], ["html", { open: "never" }]] : [["list"]],
  use: {
    baseURL: external ?? `http://127.0.0.1:${port}`,
    trace: "retain-on-failure",
    ...devices["Desktop Chrome"],
  },
  ...(external
    ? {}
    : {
        webServer: {
          command: `pnpm exec next start --port ${port}`,
          url: `http://127.0.0.1:${port}`,
          reuseExistingServer: !process.env.CI,
          timeout: 120_000,
          env: { API_INTERNAL_URL: process.env.API_INTERNAL_URL ?? "http://127.0.0.1:8080" },
        },
      }),
});
