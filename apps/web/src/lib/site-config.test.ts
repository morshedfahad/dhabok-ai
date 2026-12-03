import { describe, expect, it } from "vitest";

import { fallbackSite, invitationToken, parseSite, siteLocale } from "./site-config";

describe("site configuration", () => {
  it("keeps only languages this app ships, and a default among them", () => {
    const site = parseSite({
      name: " Acme ",
      languages: [
        { code: "bn-BD", native_name: "বাংলা" },
        { code: "fr", native_name: "Français" },
      ],
      default_language: "fr",
      sign_up: "invite_only",
    });
    expect(site).toEqual({
      name: "Acme",
      languages: [{ code: "bn-BD", nativeName: "বাংলা" }],
      defaultLanguage: "bn-BD",
      signUp: "invite_only",
    });
  });

  it("falls back to the defaults for anything malformed", () => {
    expect(parseSite(null)).toEqual(fallbackSite);
    expect(parseSite({ languages: "x", name: 3, sign_up: "maybe" })).toEqual(fallbackSite);
  });

  it("uses the visitor's choice only when it is offered", () => {
    const site = parseSite({ languages: [{ code: "en" }], default_language: "en" });
    expect(siteLocale(site, "bn-BD")).toBe("en");
    expect(siteLocale(fallbackSite, "bn-BD")).toBe("bn-BD");
    expect(siteLocale(fallbackSite, "<x>")).toBe("en");
  });

  it("finds the invitation token in the return path only", () => {
    expect(invitationToken("/invitations/accept?token=abc-123")).toBe("abc-123");
    expect(invitationToken("/orgs?token=abc")).toBeNull();
    expect(invitationToken("/invitations/accept")).toBeNull();
  });
});
