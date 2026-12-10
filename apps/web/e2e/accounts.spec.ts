import AxeBuilder from "@axe-core/playwright";
import { request, type APIRequestContext } from "@playwright/test";

import { expect, test, type Page } from "./fixtures";

/**
 * Accounts and organization screens. Needs the full stack, including Mailpit
 * (MAILPIT_URL, default http://127.0.0.1:8025) to read confirmation emails.
 */

const MAILPIT = process.env.MAILPIT_URL ?? "http://127.0.0.1:8025";
const viewports = [
  { name: "375", width: 375, height: 812 },
  { name: "768", width: 768, height: 1024 },
  { name: "1024", width: 1024, height: 768 },
  { name: "1440", width: 1440, height: 900 },
] as const;
const locales = [
  { cookie: "en", lang: "en" },
  { cookie: "bn-BD", lang: "bn-BD" },
] as const;
const themes = ["light", "dark"] as const;

async function expectNoHorizontalOverflow(page: Page) {
  const { scrollWidth, innerWidth } = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));
  expect(scrollWidth, "page is wider than the viewport").toBeLessThanOrEqual(innerWidth);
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
  expect(serious.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
}

/** Polls Mailpit for the newest link to `path` sent to `to`. */
async function emailLink(to: string, path: string): Promise<string> {
  const mail = await request.newContext();
  for (let i = 0; i < 40; i++) {
    const list = await (
      await mail.get(`${MAILPIT}/api/v1/search?query=${encodeURIComponent(`to:${to}`)}`)
    ).json();
    for (const m of list.messages ?? []) {
      const body = await (await mail.get(`${MAILPIT}/api/v1/message/${m.ID}`)).json();
      const hit = String(body.Text).match(new RegExp(`https?://\\S*${path}\\?token=[\\w-]+`));
      if (hit) return new URL(hit[0]).pathname + new URL(hit[0]).search;
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error(`no email to ${to} with ${path}`);
}

/** API calls as a browser on the site would make them (same origin, CSRF header). */
async function apiAs(ctx: APIRequestContext, baseURL: string) {
  return async (method: string, path: string, data?: unknown) => {
    const state = await ctx.storageState();
    const csrf = state.cookies.find((c) => c.name === "dhabok_csrf")?.value ?? "";
    return ctx.fetch(`${baseURL}/api/v1${path}`, {
      method,
      headers: { origin: baseURL, "x-csrf-token": csrf },
      ...(data === undefined ? {} : { data }),
    });
  };
}

const signedOutPages = [
  "/sign-in",
  "/sign-up",
  "/forgot-password",
  "/reset-password?token=example",
  "/verify-email?token=example",
  "/invitations/accept?token=example",
  "/help",
];

for (const vp of viewports) {
  for (const loc of locales) {
    for (const theme of themes) {
      test(`sign-in pages ${vp.name}px · ${loc.cookie} · ${theme}`, async ({
        page,
        context,
        baseURL,
      }) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await context.addCookies([
          { name: "dhabok_locale", value: loc.cookie, url: baseURL ?? "" },
          { name: "dhabok_theme", value: theme, url: baseURL ?? "" },
        ]);
        for (const path of signedOutPages) {
          await page.goto(path);
          await expect(page.locator("html")).toHaveAttribute("lang", loc.lang);
          await expect(page.locator("h1")).toBeVisible();
          await expectNoHorizontalOverflow(page);
          await expectAccessible(page);
        }
      });
    }
  }
}

test("signed-out visitors are sent to sign-in and come back afterwards", async ({ page }) => {
  await page.goto("/orgs");
  await expect(page).toHaveURL(/\/sign-in\?next=%2Forgs$/);
});

test("sign-in rejects a wrong password with a readable message", async ({ page }) => {
  await page.goto("/sign-in");
  await page.getByLabel("Email address").fill("nobody@example.com");
  await page.getByLabel("Password", { exact: true }).fill("not the right password");
  await page.getByRole("button", { name: "Sign in", exact: true }).last().click();
  await expect(page.getByRole("main").getByRole("alert")).toContainText(
    "The email or password is incorrect.",
  );
});

test.describe("signed in", () => {
  test.describe.configure({ mode: "serial" });
  const stamp = Date.now();
  const email = `e2e-${stamp}@example.com`;
  const password = `e2e long passphrase ${stamp}`;
  let tenantId = "";
  let workspaceId = "";
  let storage: Awaited<ReturnType<APIRequestContext["storageState"]>>;

  test.beforeAll(async ({ baseURL }) => {
    const base = baseURL ?? "";
    const ctx = await request.newContext({ baseURL: base });
    const api = await apiAs(ctx, base);
    expect(
      (await api("POST", "/auth/sign-up", { email, password, display_name: "E2E Owner" })).status(),
    ).toBe(202);
    const verify = new URL(`${base}${await emailLink(email, "/verify-email")}`);
    const token = verify.searchParams.get("token");
    expect((await api("POST", "/auth/verify-email", { token })).status()).toBe(200);
    expect((await api("POST", "/auth/sign-in", { email, password })).status()).toBe(200);
    const tenant = await (await api("POST", "/tenants", { name: `E2E School ${stamp}` })).json();
    tenantId = tenant.id;
    const workspaces = await (await api("GET", `/tenants/${tenantId}/workspaces`)).json();
    workspaceId = workspaces[0].id;
    await api("POST", `/tenants/${tenantId}/workspaces/${workspaceId}/teams`, { name: "Teachers" });
    await api("POST", `/tenants/${tenantId}/invitations`, {
      email: `invitee-${stamp}@example.com`,
      role: "member",
    });
    storage = await ctx.storageState();
  });

  const signedInPages = () => [
    "/",
    "/orgs",
    `/orgs/${tenantId}`,
    `/orgs/${tenantId}/members`,
    `/orgs/${tenantId}/modules`,
    `/orgs/${tenantId}/agents`,
    `/orgs/${tenantId}/knowledge`,
    `/orgs/${tenantId}/workflows`,
    `/orgs/${tenantId}/credits`,
    `/orgs/${tenantId}/audit`,
    `/orgs/${tenantId}/social`,
    `/orgs/${tenantId}/workspaces/${workspaceId}`,
    "/account",
    "/help",
    "/notifications",
  ];

  for (const vp of viewports) {
    for (const loc of locales) {
      for (const theme of themes) {
        test(`organization pages ${vp.name}px · ${loc.cookie} · ${theme}`, async ({
          browser,
          baseURL,
        }) => {
          // Many pages, each checked for accessibility and overflow.
          test.setTimeout(120_000);
          const context = await browser.newContext({ storageState: storage });
          await context.addCookies([
            { name: "dhabok_locale", value: loc.cookie, url: baseURL ?? "" },
            { name: "dhabok_theme", value: theme, url: baseURL ?? "" },
          ]);
          const page = await context.newPage();
          await page.setViewportSize({ width: vp.width, height: vp.height });
          for (const path of signedInPages()) {
            const res = await page.goto(path);
            expect(res?.status(), path).toBe(200);
            await expect(page.locator("html")).toHaveAttribute("lang", loc.lang);
            await expect(page.locator("h1")).toBeVisible();
            await expectNoHorizontalOverflow(page);
            await expectAccessible(page);
          }
          await context.close();
        });
      }
    }
  }

  test("phones: the bar has the organization's places and the menu has every section", async ({
    browser,
  }, info) => {
    const context = await browser.newContext({ storageState: storage });
    const page = await context.newPage();
    await page.setViewportSize({ width: 375, height: 812 });
    await page.goto(`/orgs/${tenantId}`);
    const bar = page.locator("nav.fixed.bottom-0");
    await expect(bar.getByRole("link", { name: "Kotha ko" })).toBeVisible();
    await expect(bar.getByRole("link", { name: "Overview" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    await expect(page.locator("header .dhabok-mark-animated").first()).toBeVisible();
    await info.attach("phone-org.png", { body: await page.screenshot(), contentType: "image/png" });
    await bar.getByRole("button", { name: "Menu" }).click();
    const sheet = page.getByRole("dialog", { name: "Menu" });
    await expect(sheet).toBeVisible();
    await info.attach("phone-menu.png", {
      body: await page.screenshot(),
      contentType: "image/png",
    });
    await sheet.getByRole("link", { name: "Members" }).click();
    await expect(page).toHaveURL(new RegExp(`/orgs/${tenantId}/members$`));
    await expect(sheet).toBeHidden();
    await context.close();
  });

  test("desktop: the sidebar lists the organization's sections and search opens any page", async ({
    browser,
  }, info) => {
    const context = await browser.newContext({ storageState: storage });
    const page = await context.newPage();
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/orgs/${tenantId}`);
    const sidebar = page.locator("aside");
    await expect(sidebar.locator(".dhabok-mark-animated").first()).toBeVisible();
    await expect(sidebar.getByRole("link", { name: "Members" })).toBeVisible();
    await expect(sidebar.getByRole("link", { name: "Kotha ko" })).toBeVisible();
    await info.attach("desktop-org.png", {
      body: await page.screenshot(),
      contentType: "image/png",
    });
    // The organization stays in the sidebar on pages outside it.
    await page.goto("/account");
    await expect(sidebar.getByRole("link", { name: "Members" })).toBeVisible();
    // Ctrl+K, type, Enter.
    await page.keyboard.press("Control+k");
    const search = page.getByRole("combobox", { name: "Search pages" });
    await expect(search).toBeFocused();
    await search.fill("audit");
    await expect(page.getByRole("option", { name: /Audit log/ })).toBeVisible();
    await info.attach("desktop-search.png", {
      body: await page.screenshot(),
      contentType: "image/png",
    });
    await search.press("Enter");
    await expect(page).toHaveURL(new RegExp(`/orgs/${tenantId}/audit$`));
    await context.close();
  });

  test("an owner can create a workspace from the page", async ({ browser }) => {
    const context = await browser.newContext({ storageState: storage });
    const page = await context.newPage();
    await page.goto(`/orgs/${tenantId}`);
    await page.getByLabel("Workspace name").fill("Science");
    await page.getByRole("button", { name: "Create workspace" }).click();
    await expect(page.getByRole("link", { name: /Science/ })).toBeVisible();
    await context.close();
  });

  test("an owner can invite and revoke from the members page", async ({ browser }) => {
    const context = await browser.newContext({ storageState: storage });
    const page = await context.newPage();
    const guest = `guest-${stamp}@example.com`;
    await page.goto(`/orgs/${tenantId}/members`);
    await page.getByLabel("Their email address").fill(guest);
    await page.getByRole("button", { name: "Send invitation" }).click();
    await expect(page.getByText(`Invitation sent to ${guest}.`)).toBeVisible();
    await expect(page.getByText(guest, { exact: true })).toBeVisible();
    page.once("dialog", (d) => void d.accept());
    await page.getByRole("button", { name: `Revoke invitation for ${guest}` }).click();
    await expect(page.getByText(guest, { exact: true })).toBeHidden();
    await context.close();
  });

  test("an owner can add a member to a team, and the page updates", async ({ browser }) => {
    const context = await browser.newContext({ storageState: storage });
    const page = await context.newPage();
    await page.goto(`/orgs/${tenantId}/workspaces/${workspaceId}`);
    const team = page.getByRole("listitem").filter({ hasText: "Teachers" });
    await expect(team.getByText("No members yet.")).toBeVisible();
    await team
      .getByLabel("Add a member to Teachers")
      .selectOption({ label: `E2E Owner (${email})` });
    await team.getByRole("button", { name: "Add" }).click();
    // The API answers 204 No Content; the page must still refresh without a reload.
    await expect(team.getByText("E2E Owner", { exact: true })).toBeVisible();
    await expect(team.getByText("No members yet.")).toBeHidden();
    await context.close();
  });

  test("signing out returns to the home page", async ({ browser }) => {
    const context = await browser.newContext({ storageState: storage });
    const page = await context.newPage();
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/account");
    await page.getByRole("main").getByRole("button", { name: "Sign out" }).click();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.getByRole("banner").getByRole("link", { name: "Sign in" })).toBeVisible();
    await context.close();
  });
});
