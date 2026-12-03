import { defineConfig, devices } from "@playwright/test";

/**
 * End-to-end tests for the admin site. They need the whole Compose stack and
 * an admin address that reaches Dhabok's edge proxy, for example
 * E2E_BASE_URL=http://admin.localhost:6080 (browsers send *.localhost to this
 * machine). The staff account is prepared by scripts/e2e-seed-staff.mjs.
 *
 * No retries: two-step setup happens once per account, so a retry would start
 * from a different state.
 */
export default defineConfig({
  testDir: "./e2e",
  fullyParallel: false,
  workers: 1,
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  reporter: process.env.CI ? [["github"], ["html", { open: "never" }]] : [["list"]],
  use: {
    baseURL: process.env.E2E_BASE_URL ?? "http://admin.localhost:6080",
    trace: "retain-on-failure",
    ...devices["Desktop Chrome"],
  },
});
