import { expect, test as base } from "@playwright/test";

/**
 * Playwright's `test`, failing any test in which the browser blocked something
 * under the Content Security Policy (a script, style, image or request the
 * policy doesn't allow).
 */
export const test = base.extend<{ cspViolations: string[] }>({
  cspViolations: [
    async ({ context }, use) => {
      const violations: string[] = [];
      context.on("console", (message) => {
        if (message.text().includes("Content Security Policy")) {
          violations.push(`${message.location().url}: ${message.text()}`);
        }
      });
      await use(violations);
      expect(violations, "blocked by the Content Security Policy").toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };
export type { BrowserContext, Page } from "@playwright/test";
