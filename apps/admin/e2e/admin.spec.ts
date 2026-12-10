import { createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";

import { expect, test, type Page } from "./fixtures";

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
  // After router.refresh() the title is briefly absent while it streams back.
  await expect(page).toHaveTitle(/\S/);
  // Let entrance animations (fades) finish, so contrast is measured at rest.
  await page.evaluate(() =>
    Promise.race([
      Promise.all(
        document
          .getAnimations()
          .filter((a) => Number.isFinite(Number(a.effect?.getComputedTiming().endTime)))
          .map((a) => a.finished.catch(() => undefined)),
      ),
      new Promise((resolve) => setTimeout(resolve, 1500)),
    ]),
  );
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  const serious = results.violations.filter(
    (v) => v.impact === "serious" || v.impact === "critical",
  );
  expect(
    serious.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target.join(" ")).join(", ")})`),
  ).toEqual([]);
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

test("staff set up two-step verification, then manage accounts, organizations and settings", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(300_000);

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

  // Modules and bundles. One shared test bundle is reused on every run: it
  // is given to the customer's organization, taken back, and left archived.
  const nav = page.getByRole("navigation", { name: "Admin sections" });
  await nav.getByRole("link", { name: "Modules" }).click();
  await expect(page.getByRole("heading", { name: "Modules", level: 1 })).toBeVisible();
  await expectAccessible(page);
  await nav.getByRole("link", { name: "Bundles" }).click();
  await expect(page.getByRole("heading", { name: "Bundles", level: 1 })).toBeVisible();
  const testBundle = page.getByRole("link", { name: "E2E test bundle" });
  if ((await testBundle.count()) > 0) {
    await testBundle.click();
    await page.getByRole("radio", { name: /^Active/ }).check();
    await page.getByRole("button", { name: "Save", exact: true }).click();
  } else {
    await page.getByRole("link", { name: "New bundle" }).click();
    await expectAccessible(page);
    await page.getByRole("button", { name: "Create bundle" }).click();
    await expect(page.getByText("Use 1 to 40 lowercase letters")).toBeVisible();
    await page.getByLabel("Short name").fill("e2e-test");
    await page.getByLabel("English (required)").fill("E2E test bundle");
    await page.locator('input[name="modules"]').first().check();
    await page.getByRole("button", { name: "Create bundle" }).click();
  }
  await expect(page.getByRole("heading", { name: "Bundles", level: 1 })).toBeVisible();
  await expect(testBundle).toBeVisible();
  await expectAccessible(page);

  await nav.getByRole("link", { name: "Organizations" }).click();
  await page.getByLabel("Search by name or address").fill(orgName);
  await page.getByRole("button", { name: "Search" }).click();
  await page.getByRole("link", { name: `Modules of ${orgName}` }).click();
  await expect(page.getByRole("heading", { name: `${orgName}: modules` })).toBeVisible();
  await page.getByLabel("Bundle to give").selectOption({ label: "E2E test bundle" });
  await page.getByRole("button", { name: "Give" }).first().click();
  await expect(page.getByRole("button", { name: "Remove E2E test bundle" })).toBeVisible();
  await expectAccessible(page);

  // With the bundle's Agents module, the customer sets up an agent on the
  // site: create, change (a new version), and restore the first version.
  const customer = await page.context().browser()!.newContext({ baseURL: WEB_URL });
  const shop = await customer.newPage();
  await shop.goto("/sign-in");
  await shop.getByLabel("Email address").fill(member.email);
  await shop.getByLabel("Password", { exact: true }).fill(member.password);
  await shop.getByRole("button", { name: "Sign in", exact: true }).last().click();
  await shop.waitForURL((url) => !url.pathname.startsWith("/sign-in"));
  await shop.goto("/orgs");
  await shop
    .getByRole("link", { name: new RegExp(orgName) })
    .first()
    .click();
  await shop
    .getByRole("navigation", { name: "Organization sections" })
    .getByRole("link", { name: "Agents" })
    .click();
  await expect(shop.getByRole("heading", { name: "Agents", level: 1 })).toBeVisible();
  await expectAccessible(shop);
  await shop
    .getByRole("link", { name: /^New agent in / })
    .first()
    .click();
  await expect(shop.getByRole("heading", { level: 1 })).toContainText("New agent in");
  await shop.getByRole("button", { name: "Create agent" }).click();
  await expect(shop.getByText("Enter a name (up to 100 characters).")).toBeVisible();
  await shop.getByLabel("Name", { exact: true }).fill("Homework helper");
  await shop.getByLabel("Instructions").fill("Help students with homework. Be brief.");
  await shop.getByRole("button", { name: "Create agent" }).click();
  await expect(shop.getByRole("heading", { name: "Homework helper", level: 1 })).toBeVisible();
  await expect(shop.getByText("Version 1 ·")).toBeVisible();
  await expectAccessible(shop);
  await shop.getByLabel("Instructions").fill("Help students with homework. Answer in Bangla.");
  await shop.getByRole("button", { name: "Save changes" }).click();
  await expect(shop.getByText("Version 2 ·")).toBeVisible();
  shop.once("dialog", (d) => void d.accept());
  await shop.getByRole("button", { name: "Restore version 1" }).click();
  await expect(shop.getByText("Version 3 ·")).toBeVisible();
  await expect(shop.getByText("restored from version 1")).toBeVisible();
  await expect(shop.getByLabel("Instructions")).toHaveValue(
    "Help students with homework. Be brief.",
  );
  await expectAccessible(shop);
  // Chat: the message is kept and a reply (or, without a model, the reason
  // there is none) appears; the conversation is listed by its first line.
  await shop.getByRole("link", { name: "Chat with this agent" }).click();
  await expect(
    shop.getByRole("heading", { name: "Chat with Homework helper", level: 1 }),
  ).toBeVisible();
  await expect(shop.getByRole("button", { name: "Send", exact: true })).toBeDisabled();
  await shop.getByLabel("Message", { exact: true }).fill("Say hello in one word");
  await shop.getByLabel("Message", { exact: true }).press("Enter");
  await expect(shop.getByRole("link", { name: "Say hello in one word" })).toBeVisible({
    timeout: 60_000,
  });
  await expect(shop.getByLabel("Message", { exact: true })).toHaveValue("");
  await expect(shop).toHaveURL(/\/chat\?c=/);
  await expectAccessible(shop);
  await page.getByRole("button", { name: "Remove E2E test bundle" }).click();
  await page.getByRole("group").getByRole("button", { name: "Remove" }).click();
  await expect(page.getByText("No bundles.")).toBeVisible();

  // Credits: staff add some with a reason; the customer sees it in the history.
  await nav.getByRole("link", { name: "Organizations" }).click();
  await page.getByLabel("Search by name or address").fill(orgName);
  await page.getByRole("button", { name: "Search" }).click();
  await page.getByRole("link", { name: `Credits of ${orgName}` }).click();
  await expect(page.getByRole("heading", { name: `Credits: ${orgName}` })).toBeVisible();
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.getByText("Enter a number other than 0")).toBeVisible();
  await page.getByLabel("Credits", { exact: true }).fill("25");
  await page.getByLabel("Reason").fill("E2E top-up");
  await page.getByRole("button", { name: "Apply" }).click();
  await expect(page.getByText("Done. The balance is updated.")).toBeVisible();
  await expect(page.getByRole("cell", { name: /E2E top-up/ }).first()).toBeVisible();
  await expectAccessible(page);
  await shop
    .getByRole("navigation", { name: "Organization sections" })
    .getByRole("link", { name: "Credits" })
    .click();
  await expect(shop.getByRole("heading", { name: "Credits", level: 1 })).toBeVisible();
  await expect(shop.getByRole("cell", { name: /E2E top-up/ }).first()).toBeVisible();
  await expectAccessible(shop);
  await customer.close();

  await nav.getByRole("link", { name: "Bundles" }).click();
  await testBundle.click();
  await page.getByRole("radio", { name: /^Archived/ }).check();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Bundles", level: 1 })).toBeVisible();

  // AI models: the page, and the connect form refusing a non-Azure address.
  // Nothing is saved (the test site may hold the real provider).
  await nav.getByRole("link", { name: "AI models" }).click();
  await expect(page.getByRole("heading", { name: "AI models", level: 1 })).toBeVisible();
  const endpoint = page.locator("#provider-new-endpoint");
  if (!(await endpoint.isVisible())) {
    await page.getByText("Connect Azure OpenAI", { exact: true }).click();
  }
  await endpoint.fill("https://example.com");
  await page.locator("#provider-new-key").fill("not-a-real-key-123");
  await page.getByRole("button", { name: "Connect", exact: true }).click();
  await expect(page.getByText("Enter your Azure OpenAI endpoint")).toBeVisible();
  await expectAccessible(page);

  // Agent templates: the add form explains what is missing. Nothing is saved.
  await nav.getByRole("link", { name: "Agent templates" }).click();
  await expect(page.getByRole("heading", { name: "Agent templates", level: 1 })).toBeVisible();
  const instructions = page.locator("#tpl-new-instructions");
  if (!(await instructions.isVisible())) {
    await page.getByText("Add a template", { exact: true }).click();
  }
  await page.getByRole("button", { name: "Add template" }).click();
  await expect(page.getByText("Write instructions (up to 20,000 characters).")).toBeVisible();
  await instructions.fill("Help parents with school questions.");
  await page.getByRole("button", { name: "Add template" }).click();
  await expect(page.getByText("Enter a name in the default language.")).toBeVisible();
  await expectAccessible(page);

  // Settings: rename the site, then put the name back (this may run against a
  // shared test site, so every change here is undone).
  await page
    .getByRole("navigation", { name: "Admin sections" })
    .getByRole("link", { name: "Settings" })
    .click();
  await expect(page.getByRole("heading", { name: "Settings", level: 1 })).toBeVisible();
  const siteName = page.getByLabel("Site name");
  const originalName = await siteName.inputValue();
  await siteName.fill(" ");
  await page.getByRole("button", { name: "Save", exact: true }).first().click();
  await expect(page.getByText("Enter a name (up to 100 characters).")).toBeVisible();
  await siteName.fill(`${originalName} (test)`);
  await page.getByRole("button", { name: "Save", exact: true }).first().click();
  await expect(page.getByText("Saved.", { exact: true })).toBeVisible();
  await page.reload();
  await expect(page.getByLabel("Site name")).toHaveValue(`${originalName} (test)`);
  await page.getByLabel("Site name").fill(originalName);
  await page.getByRole("button", { name: "Save", exact: true }).first().click();
  await expect(page.getByText("Saved.", { exact: true })).toBeVisible();

  // Email: save the settings in use here, send a test email, switch back.
  await expect(page.getByText(/server's own email settings/)).toBeVisible();
  await page.getByLabel("Port").fill("0");
  await page.getByRole("button", { name: "Save email settings" }).click();
  await expect(page.getByText("Enter a port from 1 to 65535.")).toBeVisible();
  await page.reload();
  await page.getByRole("button", { name: "Save email settings" }).click();
  await expect(page.getByText(/^Saved\. New emails use/)).toBeVisible();
  await expect(page.getByText(/were saved here and are in use/)).toBeVisible();
  await expectAccessible(page);
  await page.getByRole("button", { name: "Send test email" }).click();
  await expect(page.getByText(`Sent to ${staff.email}.`, { exact: false })).toBeVisible();
  await page.getByRole("button", { name: "Switch back" }).click();
  await page.getByRole("group").getByRole("button", { name: "Switch back" }).click();
  await expect(page.getByText(/server's own email settings/)).toBeVisible();

  // Email templates: preview safely, publish, then publish the old text again.
  await page
    .getByRole("navigation", { name: "Admin sections" })
    .getByRole("link", { name: "Emails" })
    .click();
  await expect(page.getByRole("heading", { name: "Email templates", level: 1 })).toBeVisible();
  await page
    .getByRole("link", { name: /Language: en/ })
    .first()
    .click();
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  const subject = page.getByLabel("Subject");
  const originalSubject = await subject.inputValue();
  const html = page.getByLabel("HTML body");
  await html.fill("<p>No link here</p>");
  await page.getByRole("button", { name: "Preview" }).click();
  await expect(page.getByText(/Include \{\{link\}\}/)).toBeVisible();
  await html.fill(
    '<p>{{site_name}}</p><a href="{{link}}">Open</a><script>parent.document.title="x"</script>',
  );
  await subject.fill("E2E subject for {{site_name}}");
  await page.getByRole("button", { name: "Preview" }).click();
  await expect(page.getByTestId("preview-subject")).toHaveText(`E2E subject for ${originalName}`);
  const frame = page.frameLocator('iframe[title="HTML preview"]');
  await expect(frame.getByRole("link", { name: "Open" })).toBeVisible();
  expect(await page.title()).not.toBe("x");
  await expectAccessible(page);
  await page.getByRole("button", { name: "Publish new version" }).click();
  const published = page.getByText(/^Published as version \d+\.$/);
  await expect(published).toBeVisible();
  const version = Number((await published.textContent())?.match(/\d+/)?.[0]);
  // Wait for the history to list the new version, then load the one before it.
  await expect(page.getByText(`Version ${version} · in use`)).toBeVisible();
  await page.getByRole("button", { name: `Load version ${version - 1}` }).click();
  await expect(subject).toHaveValue(originalSubject);
  await page.getByRole("button", { name: "Publish new version" }).click();
  await expect(page.getByText(/^Published as version \d+\.$/)).toBeVisible();
  await page.reload();
  await expect(page.getByLabel("Subject")).toHaveValue(originalSubject);

  // Languages: turn Bangla off for the customer site, then on again.
  await page
    .getByRole("navigation", { name: "Admin sections" })
    .getByRole("link", { name: "Languages" })
    .click();
  await expect(page.getByRole("heading", { name: "Languages", level: 1 })).toBeVisible();
  await expectAccessible(page);
  const siteLanguages = async () =>
    ((await (await page.request.get(`${WEB_URL}/api/v1/site`)).json()) as { languages: unknown[] })
      .languages.length;
  const before = await siteLanguages();
  await page.getByRole("button", { name: "Turn off: Bangla (Bangladesh)" }).click();
  await expect(page.getByRole("button", { name: "Turn on: Bangla (Bangladesh)" })).toBeVisible();
  expect(await siteLanguages()).toBe(before - 1);
  await page.getByRole("button", { name: "Turn on: Bangla (Bangladesh)" }).click();
  await expect(page.getByRole("button", { name: "Turn off: Bangla (Bangladesh)" })).toBeVisible();
  expect(await siteLanguages()).toBe(before);

  // Sign-up policy: invitation only, then open again.
  const signUpMode = async () =>
    ((await (await page.request.get(`${WEB_URL}/api/v1/site`)).json()) as { sign_up: string })
      .sign_up;
  await page.goto("/settings");
  await page.getByLabel("By invitation only").check();
  await page.getByRole("button", { name: "Save", exact: true }).nth(1).click();
  await expect(page.getByText("Saved.", { exact: true })).toBeVisible();
  expect(await signUpMode()).toBe("invite_only");
  await page.reload();
  await page.getByLabel("Anyone can sign up").check();
  await page.getByRole("button", { name: "Save", exact: true }).nth(1).click();
  await expect(page.getByText("Saved.", { exact: true })).toBeVisible();
  expect(await signUpMode()).toBe("open");

  // Branding: a logo and a brand colour reach the customer site, then are undone.
  const site = async () =>
    (await (await page.request.get(`${WEB_URL}/api/v1/site`)).json()) as {
      brand: { light: { primary: string } | null };
      logo: { light: string | null };
    };
  await page
    .getByRole("navigation", { name: "Admin sections" })
    .getByRole("link", { name: "Branding" })
    .click();
  await expect(page.getByRole("heading", { name: "Branding", level: 1 })).toBeVisible();
  await expectAccessible(page);
  await page.locator("#logo-light").setInputFiles({
    name: "logo.svg",
    mimeType: "image/svg+xml",
    buffer: Buffer.from(
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="#0b7a4b"/></svg>',
    ),
  });
  await expect(page.getByRole("img", { name: "Current Logo for light mode" })).toBeVisible();
  const logo = (await site()).logo.light;
  expect(logo).toMatch(/^\/api\/v1\/site\/logo\/light\?v=/);
  const served = await page.request.get(`${WEB_URL}${logo}`);
  expect(served.headers()["content-type"]).toBe("image/svg+xml");
  expect(served.headers()["content-security-policy"]).toContain("sandbox");
  await page.getByRole("button", { name: "Remove: Logo for light mode" }).click();
  await expect(page.getByRole("button", { name: "Upload: Logo for light mode" })).toBeVisible();
  expect((await site()).logo.light).toBeNull();

  const buttons = page.getByLabel("Buttons, light mode", { exact: true });
  await buttons.fill("#ffd400");
  await expect(page.getByText("This colour is hard to read on light backgrounds")).toBeVisible();
  await buttons.fill("#0b7a4b");
  await page.getByLabel("Tile", { exact: true }).fill("#1e3a8a");
  await page.getByLabel("Page, light mode", { exact: true }).fill("#f7f7f2");
  await page.getByRole("button", { name: "Save colours" }).click();
  await expect(page.getByText("Saved.", { exact: true })).toBeVisible();
  const saved = (await site()) as Awaited<ReturnType<typeof site>> & {
    icon: { tile: string };
    surfaces: { light: { background: string } };
  };
  expect(saved.brand.light?.primary).toBe("#0b7a4b");
  expect(saved.icon.tile).toBe("#1e3a8a");
  expect(saved.surfaces.light.background).toBe("#f7f7f2");
  // The tab icon follows the icon colour (the site re-reads settings every 15 s).
  const markSvg = async () => (await page.request.get(`${WEB_URL}/brand-icon/mark.svg`)).text();
  await expect.poll(markSvg, { timeout: 30_000 }).toContain("#1e3a8a");
  await page.getByRole("button", { name: "Use built-in colours" }).click();
  await expect(buttons).toHaveValue("");
  expect((await site()).brand.light).toBeNull();

  // An uploaded app icon replaces the built-in one, then is removed.
  await page.locator("#logo-icon").setInputFiles({
    name: "icon.svg",
    mimeType: "image/svg+xml",
    buffer: Buffer.from(
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="#7c2d12"/></svg>',
    ),
  });
  await expect(page.getByRole("img", { name: "Current App icon" })).toBeVisible();
  await expect.poll(markSvg, { timeout: 30_000 }).toContain("#7c2d12");
  await page.getByRole("button", { name: "Remove: App icon" }).click();
  await expect(page.getByRole("button", { name: "Upload: App icon" })).toBeVisible();

  // Roles and the audit log show the catalogue and every change made above.
  await page.goto("/roles");
  await expect(page.getByRole("heading", { name: "platform_owner" })).toBeVisible();
  await page.goto("/audit");
  await expect(page.getByText("Changed an account's status").first()).toBeVisible();
  await expect(page.getByText("Changed an organization's status").first()).toBeVisible();
  await expect(page.getByText("Gave a staff role").first()).toBeVisible();
  await expect(page.getByText("Renamed the site").first()).toBeVisible();
  await expect(page.getByText("Published an email template").first()).toBeVisible();
  await expect(page.getByText("Changed a language").first()).toBeVisible();
  await expect(page.getByText("Uploaded a logo").first()).toBeVisible();
  await expect(page.getByText("Gave a bundle to an organization").first()).toBeVisible();
  await expect(page.getByText("Removed a bundle from an organization").first()).toBeVisible();
  await expect(page.getByText("Changed the brand colours").first()).toBeVisible();
  await expect(page.getByText("Changed who can sign up").first()).toBeVisible();

  // Every section at phone and desktop widths, both languages and themes.
  for (const width of [375, 1440]) {
    for (const locale of ["en", "bn-BD"]) {
      for (const theme of ["light", "dark"]) {
        await page.context().addCookies([
          { name: "dhabok_locale", value: locale, url: baseURL! },
          { name: "dhabok_theme", value: theme, url: baseURL! },
        ]);
        await page.setViewportSize({ width, height: 900 });
        for (const path of [
          "/",
          "/users",
          "/organizations",
          "/roles",
          "/modules",
          "/bundles",
          "/bundles/new",
          "/ai",
          "/agent-templates",
          "/tools",
          "/knowledge",
          "/credits",
          "/settings",
          "/languages",
          "/branding",
          "/email-templates",
          "/email-templates/verify_email/en",
          "/audit",
        ]) {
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
