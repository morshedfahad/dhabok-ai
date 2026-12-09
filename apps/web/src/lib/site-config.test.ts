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
      google_sign_in: true,
      email_code: true,
    });
    expect(site).toEqual({
      name: "Acme",
      languages: [{ code: "bn-BD", nativeName: "বাংলা" }],
      defaultLanguage: "bn-BD",
      signUp: "invite_only",
      brand: { light: null, dark: null },
      logos: { light: null, dark: null },
      googleSignIn: true,
      emailCode: true,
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

describe("branding", () => {
  it("reads brand colours and logo addresses, ignoring anything malformed", () => {
    const site = parseSite({
      brand: { light: { primary: "#0b7a4b", primary_fg: "#ffffff" }, dark: { primary: "blue" } },
      logo: { light: "/api/v1/site/logo/light?v=ab12", dark: "javascript:alert(1)" },
    });
    expect(site.brand).toEqual({
      light: { primary: "#0b7a4b", primaryFg: "#ffffff" },
      dark: null,
    });
    expect(site.logos).toEqual({ light: "/api/v1/site/logo/light?v=ab12", dark: null });
    expect(parseSite(null).brand).toEqual(fallbackSite.brand);
  });
});
