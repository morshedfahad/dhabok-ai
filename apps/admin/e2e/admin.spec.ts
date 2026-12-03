import { createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

/**
 * The Admin Portal end to end. Run e2e/seed.mjs first and make its staff
 * account a platform owner (see the CI workflow). Two-step setup happens once
 * per account, so the staff journey is one test.
 */

interface Account {
  email: string;
  password: string;
  name: string;
}
const { staff, member, orgName } = JSON.parse(
  readFileSync(join(import.meta.dirname, ".accounts.json"), "utf8"),
) as { staff: Account; member: Account; orgName: string };

/** The customer site, to check it refuses admin API calls. */
const WEB_URL = process.env.E2E_WEB_URL ?? "http://localhost:6080";

/** RFC 6238 code (SHA-1, 6 digits, 30 s) for a Base32 secret, as an authenticator app makes it. */
function totp(secret: string, at = Date.now()): string {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = "";
  for (const ch of secret.replace(/[\s=]/g, "").toUpperCase()) {
    bits += alphabet.indexOf(ch).toString(2).padStart(5, "0");
  }
  const key = Buffer.from(bits.match(/.{8}/g)?.map((b) => Number.parseInt(b, 2)) ?? []);
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(at / 1000 / 30)));
  const h = createHmac("sha1", key).update(counter).digest();
  const offset = (h.at(-1) ?? 0) & 0xf;
  return String((h.readUInt32BE(offset) & 0x7fffffff) % 1_000_000).padStart(6, "0");
}

async function expectAccessible(page: Page) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  const serious = results.violations.filter(
    (v) => v.impact === "serious" || v.impact === "critical",
  );
  expect(serious.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
}

async function expectNoHorizontalOverflow(page: Page) {
  const { scrollWidth, innerWidth } = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));
  expect(scrollWidth, "page is wider than the viewport").toBeLessThanOrEqual(innerWidth);
}

async function signIn(page: Page, account: Account) {
  await page.getByLabel("Email").fill(account.email);
  await page.getByLabel("Password").fill(account.password);
  await page.getByRole("button", { name: "Sign in" }).click();
}

test("the sign-in page works on phones and desktops, in both languages", async ({
  page,
  baseURL,
}) => {
  for (const width of [375, 1440]) {
    for (const locale of ["en", "bn-BD"]) {
      await page.context().addCookies([{ name: "dhabok_locale", value: locale, url: baseURL! }]);
      await page.setViewportSize({ width, height: 900 });
      await page.goto("/");
      await expect(page).toHaveURL(/\/sign-in\?next=%2F$/);
      await expect(page.locator("html")).toHaveAttribute("lang", locale);
      await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
      await expectNoHorizontalOverflow(page);
      await expectAccessible(page);
    }
  }
});

test("a customer account gets no admin access", async ({ page }) => {
  await page.goto("/sign-in");
  await signIn(page, member);
  await expect(page.getByRole("heading", { name: "No admin access" })).toBeVisible();
  await expect(page.getByText(member.email)).toBeVisible();
  await expectAccessible(page);
  await page.goto("/users");
  await expect(page).toHaveURL(/\/no-access$/);
});

test("the customer site does not pass admin API calls on", async ({ request }) => {
  const res = await request.get(`${WEB_URL}/api/v1/admin/me`);
  expect(res.status()).toBe(404);
});

test("staff set up two-step verification, then manage accounts and organizations", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(180_000);

  // Signing in sends staff through two-step setup, then back where they were going.
  await page.goto("/users");
  await expect(page).toHaveURL(/\/sign-in\?next=%2Fusers$/);
  await signIn(page, staff);
  await expect(page).toHaveURL(/\/two-step\?next=%2Fusers$/);
  await expectAccessible(page);
  await page.getByRole("button", { name: "Set up two-step verification" }).click();
  await expect(page.getByRole("img", { name: /QR code/ })).toBeVisible();
  await expectAccessible(page);
  const secret = (await page.getByTestId("mfa-secret").textContent()) ?? "";
  expect(secret.replace(/\s/g, "")).toMatch(/^[A-Z2-7]{32}$/);

  // A wrong code is refused with a clear message.
  await page.getByLabel("Code the app now shows").fill("000000");
  await page.getByRole("button", { name: "Confirm" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "That code is wrong" })).toBeVisible();

  await page.getByLabel("Code the app now shows").fill(totp(secret));
  await page.getByRole("button", { name: "Confirm" }).click();
  const codes = page.getByRole("list", { name: "Recovery codes" }).getByRole("listitem");
  await expect(codes).toHaveCount(10);
  await expectAccessible(page);
  const continueButton = page.getByRole("button", { name: "Continue" });
  await expect(continueButton).toBeDisabled();
  await page.getByLabel("I have saved these codes somewhere safe").check();
  await continueButton.click();

  // Accounts: find the customer and disable, then re-enable, their account.
  await expect(page).toHaveURL(/\/users$/);
  await expect(page.getByRole("heading", { name: "Accounts", level: 1 })).toBeVisible();
  await page.getByLabel("Search by email or name").fill(member.email);
  await page.getByRole("button", { name: "Search" }).click();
  await page.getByRole("link", { name: member.name }).click();
  await expect(page.getByRole("heading", { name: member.name })).toBeVisible();
  await page.getByRole("button", { name: "Disable account" }).click();
  await expect(page.getByText(`Disabling signs ${member.email} out everywhere`)).toBeVisible();
  await page.getByRole("group").getByRole("button", { name: "Disable account" }).click();
  await expect(page.getByText("Disabled", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Enable account" }).click();
  await page.getByRole("group").getByRole("button", { name: "Enable account" }).click();
  await expect(page.getByRole("button", { name: "Disable account" })).toBeVisible();

  // Staff can't change their own account's status.
  await page.goto("/users");
  await page.getByLabel("Search by email or name").fill(staff.email);
  await page.getByRole("button", { name: "Search" }).click();
  await page.getByRole("link", { name: staff.name }).click();
  await expect(page.getByText("This is your own account.")).toBeVisible();

  // Organizations: suspend and reactivate the customer's organization.
  await page
    .getByRole("navigation", { name: "Admin sections" })
    .getByRole("link", { name: "Organizations" })
    .click();
  await page.getByLabel("Search by name or address").fill(orgName);
  await page.getByRole("button", { name: "Search" }).click();
  await page.getByRole("button", { name: `Suspend ${orgName}` }).click();
  await page.getByRole("group").getByRole("button", { name: "Suspend" }).click();
  await expect(page.getByText("Suspended", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: `Reactivate ${orgName}` }).click();
  await page.getByRole("group").getByRole("button", { name: "Reactivate" }).click();
  await expect(page.getByRole("button", { name: `Suspend ${orgName}` })).toBeVisible();

  // Roles and the audit log show the catalogue and every change made above.
  await page.goto("/roles");
  await expect(page.getByRole("heading", { name: "platform_owner" })).toBeVisible();
  await page.goto("/audit");
  await expect(page.getByText("Changed an account's status").first()).toBeVisible();
  await expect(page.getByText("Changed an organization's status").first()).toBeVisible();
  await expect(page.getByText("Gave a staff role").first()).toBeVisible();

  // Every section at phone and desktop widths, both languages and themes.
  for (const width of [375, 1440]) {
    for (const locale of ["en", "bn-BD"]) {
      for (const theme of ["light", "dark"]) {
        await page.context().addCookies([
          { name: "dhabok_locale", value: locale, url: baseURL! },
          { name: "dhabok_theme", value: theme, url: baseURL! },
        ]);
        await page.setViewportSize({ width, height: 900 });
        for (const path of ["/", "/users", "/organizations", "/roles", "/audit"]) {
          await page.goto(path);
          await expect(page.locator("html")).toHaveAttribute("lang", locale);
          await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
          await expectNoHorizontalOverflow(page);
          await expectAccessible(page);
        }
      }
    }
  }

  // Signing out ends the admin session.
  await page.context().addCookies([{ name: "dhabok_locale", value: "en", url: baseURL! }]);
  await page.goto("/");
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page).toHaveURL(/\/sign-in$/);
  await page.goto("/users");
  await expect(page).toHaveURL(/\/sign-in\?next=%2Fusers$/);
});
