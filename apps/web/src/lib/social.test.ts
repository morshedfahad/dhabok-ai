import { describe, expect, it } from "vitest";

import {
  isOpen,
  knownError,
  knownReason,
  localToIso,
  mediaProblem,
  minLocal,
  needsPicture,
  pickTab,
  textLimit,
} from "./social";

describe("social helpers", () => {
  it("picks a known tab", () => {
    expect(pickTab("comments")).toBe("comments");
    expect(pickTab("nope")).toBe("posts");
  });

  it("fits text and pictures to the chosen platforms", () => {
    expect(textLimit(["facebook"])).toBe(63_206);
    expect(textLimit(["facebook", "instagram"])).toBe(2_200);
    expect(textLimit(["x", "instagram"])).toBe(280);
    expect(needsPicture(["facebook"])).toBe(false);
    expect(needsPicture(["facebook", "instagram"])).toBe(true);
  });

  it("knows which posts are still open", () => {
    expect(isOpen("pending")).toBe(true);
    expect(isOpen("failed")).toBe(true);
    expect(isOpen("published")).toBe(false);
  });

  it("turns local times into RFC 3339", () => {
    expect(localToIso("")).toBeNull();
    expect(localToIso("nonsense")).toBeNull();
    expect(localToIso("2027-01-02T10:30")).toMatch(/^2027-01-0\dT\d\d:30:00\.000Z$/);
    expect(minLocal(new Date("2027-01-02T10:00:00Z"))).toMatch(/^2027-01-0\dT\d\d:05$/);
  });

  it("explains known errors", () => {
    expect(knownError({ fields: [{ field: "media_id", code: "required" }] })).toBe(
      "media_id_required",
    );
    expect(knownError({ fields: [{ field: "x", code: "y" }] })).toBeNull();
    expect(knownReason({ reason: "meta_not_configured" })).toBe("meta_not_configured");
    expect(knownReason(null)).toBeNull();
  });

  it("checks pictures and videos against the platforms", () => {
    expect(mediaProblem(["youtube"], "video/mp4")).toBeNull();
    expect(mediaProblem(["youtube", "tiktok"], "video/mp4")).toBeNull();
    expect(mediaProblem(["youtube"], "image/png")).toBe("videoRequired");
    expect(mediaProblem(["tiktok", "facebook"], "video/mp4")).toBe("videoNotHere");
    expect(mediaProblem(["tiktok"], "image/jpeg")).toBeNull();
    expect(mediaProblem(["youtube"], null)).toBeNull();
  });
});
