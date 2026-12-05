import { describe, expect, it } from "vitest";

import en from "../../../messages/en.json";
import { replyErrorKey } from "./chat-panel";

describe("replyErrorKey", () => {
  it("has a message for every known code and a fallback", () => {
    for (const code of ["no_model", "rate_limited", "empty_reply", "something_new", null]) {
      const [, key] = replyErrorKey(code).split(".");
      expect(en.chat.replyError).toHaveProperty(key ?? "");
    }
    expect(replyErrorKey("something_new")).toBe("replyError.other");
  });
});
