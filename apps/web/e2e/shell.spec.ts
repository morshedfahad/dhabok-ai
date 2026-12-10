import AxeBuilder from "@axe-core/playwright";
import { expect, test, type BrowserContext, type Page } from "./fixtures";

const viewports = [
  { name: "375", width: 375, height: 812 },
  { name: "768", width: 768, height: 1024 },
  { name: "1024", width: 1024, height: 768 },
  { name: "1440", width: 1440, height: 900 },
] as const;
const locales = [
  { cookie: "en", lang: "en", home: "Home", statusTitle: "System status" },
  { cookie: "bn-BD", lang: "bn-BD", home: "হোম", statusTitle: "সিস্টেমের অবস্থা" },
] as const;
const themes = ["light", "dark"] as const;

async function setPrefs(context: BrowserContext, baseURL: string, prefs: Record<string, string>) {
  await context.addCookies(
    Object.entries(prefs).map(([name, value]) => ({ name, value, url: baseURL })),
  );
}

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

for (const vp of viewports) {
  for (const loc of locales) {
    for (const theme of themes) {
      test(`shell ${vp.name}px · ${loc.cookie} · ${theme}`, async ({
        page,
        context,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await setPrefs(context, baseURL ?? "", { dhabok_locale: loc.cookie, dhabok_theme: theme });

        for (const path of ["/", "/status"]) {
          await page.goto(path);
          await expect(page.locator("html")).toHaveAttribute("lang", loc.lang);
          await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
          await expect(page.locator("h1")).toBeVisible();
          await expectNoHorizontalOverflow(page);
          await expectAccessible(page);

          const sidebar = page.locator("aside");
          const bottomBar = page.locator("nav.fixed.bottom-0");
          if (vp.width < 768) {
            await expect(sidebar).toBeHidden();
            await expect(bottomBar).toBeVisible();
          } else {
            await expect(sidebar).toBeVisible();
            await expect(bottomBar).toBeHidden();
          }
          await info.attach(`${vp.name}-${loc.cookie}-${theme}${path.replace("/", "-")}.png`, {
            body: await page.screenshot({ fullPage: true }),
            contentType: "image/png",
          });
        }

        // The status page shows live readiness from the API.
        await expect(page.getByRole("heading", { level: 1 })).toHaveText(loc.statusTitle);
        await expect(page.locator("tbody tr")).toHaveCount(4);
      });
    }
  }
}

test("pages carry a strict Content Security Policy with a fresh nonce", async ({
  page,
  cspViolations,
}) => {
  const nonces: string[] = [];
  for (let i = 0; i < 2; i++) {
    const response = await page.goto("/");
    const policy = response?.headers()["content-security-policy"] ?? "";
    expect(policy).toContain("'strict-dynamic'");
    expect(policy).toContain("frame-ancestors 'none'");
    expect(policy).not.toContain("unsafe-eval");
    const nonce = /'nonce-([^']+)'/.exec(policy)?.[1] ?? "";
    expect(nonce).not.toBe("");
    nonces.push(nonce);
  }
  expect(nonces[0]).not.toBe(nonces[1]);
  // Injected markup can't run code: an inline event handler is blocked.
  const ran = await page.evaluate(async () => {
    document.body.insertAdjacentHTML(
      "beforeend",
      '<img src="/missing.png" alt="" onerror="window.__injected = true">',
    );
    await new Promise((r) => setTimeout(r, 500));
    return (window as unknown as { __injected?: boolean }).__injected === true;
  });
  expect(ran).toBe(false);
  // The browser reported the block; that one was expected.
  await expect.poll(() => cspViolations.length).toBeGreaterThan(0);
  cspViolations.length = 0;
});

test("every navigation link goes to a real page", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  const hrefs = await page
    .locator("aside nav a")
    .evaluateAll((links) => links.map((a) => a.getAttribute("href") ?? ""));
  expect(hrefs.length).toBeGreaterThan(0);
  for (const href of hrefs) {
    const res = await page.goto(href);
    expect(res?.status(), href).toBe(200);
  }
});

test("the current page is marked with aria-current", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/status");
  await expect(page.locator('aside a[aria-current="page"]')).toHaveAttribute("href", "/status");
});

test("sidebar collapses, and the choice survives a reload", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  const aside = page.locator("aside");
  const toggle = aside.getByRole("button");
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  const wide = (await aside.boundingBox())?.width ?? 0;

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect.poll(async () => (await aside.boundingBox())?.width ?? 0).toBeLessThan(wide);

  await expect
    .poll(
      async () => (await page.context().cookies()).find((c) => c.name === "dhabok_sidebar")?.value,
    )
    .toBe("collapsed");
  await page.reload();
  await expect(aside.getByRole("button")).toHaveAttribute("aria-expanded", "false");
});

test("mobile More sheet opens as a dialog and closes with Escape", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 });
  await page.goto("/");
  await page.getByRole("button", { name: "More" }).click();
  const dialog = page.getByRole("dialog", { name: "More" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Dark" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
});

test("theme and language can be changed from the preferences", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  const panel = page.locator("header details");
  const openPanel = async () => {
    if (!(await panel.evaluate((d) => (d as HTMLDetailsElement).open))) {
      await panel.locator("summary").click();
    }
  };
  await openPanel();
  await page.getByRole("button", { name: "Dark" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await openPanel();
  await page.getByRole("button", { name: "বাংলা" }).click();
  await expect(page.locator("html")).toHaveAttribute("lang", "bn-BD");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("আপনার ব্যবসার জন্য একটি AI টিম");
});

test("keyboard users can skip to the main content", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await page.keyboard.press("Tab");
  const skip = page.getByRole("link", { name: "Skip to main content" });
  await expect(skip).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator("main")).toBeFocused();
});

test("reduced motion turns transitions off", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  const duration = await page
    .locator("aside")
    .evaluate((el) => parseFloat(getComputedStyle(el).transitionDuration));
  expect(duration).toBeLessThan(0.001);
});

test("motion is on when reduced motion isn't requested", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  const duration = await page
    .locator("aside")
    .evaluate((el) => parseFloat(getComputedStyle(el).transitionDuration));
  expect(duration).toBeGreaterThan(0.1);
});
