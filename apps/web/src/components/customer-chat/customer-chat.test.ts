import { describe, expect, it } from "vitest";

import { actionsFor } from "./conversation-actions";
import { readSession, storageKey } from "./visitor-chat";
import { embedCode, parseOrigins } from "./widget-form";

describe("chat box setup", () => {
  it("reads one site per line or comma", () => {
    expect(parseOrigins(" https://a.com\n\nhttps://b.com, https://c.com ")).toEqual([
      "https://a.com",
      "https://b.com",
      "https://c.com",
    ]);
  });

  it("makes the embed code", () => {
    expect(embedCode("https://dhabok.example", "k".repeat(43))).toBe(
      `<script src="https://dhabok.example/widget.js" data-key="${"k".repeat(43)}" async></script>`,
    );
  });
});

describe("visitor sessions", () => {
  it("only accepts stored sessions that look right", () => {
    const good = {
      conversation_id: "01a25d22-3ecd-7117-9293-ca05e751ab1f",
      token: "a".repeat(43),
    };
    expect(readSession(JSON.stringify(good))).toEqual(good);
    expect(readSession(null)).toBeNull();
    expect(readSession("{")).toBeNull();
    expect(readSession(JSON.stringify({ ...good, token: "short" }))).toBeNull();
    expect(storageKey("abc")).toBe("dhabok-chat:abc");
  });
});

describe("inbox actions", () => {
  const item = {
    id: "c",
    channel: "web" as const,
    widget_id: "w",
    widget_name: "Help",
    preview: "",
    last_message_at: "",
  };
  it("depends on the status and who has it", () => {
    expect(actionsFor({ mine: false, item: { ...item, status: "solved" } })).toEqual(["reopen"]);
    expect(actionsFor({ mine: false, item: { ...item, status: "open" } })).toEqual([
      "take_over",
      "solve",
    ]);
    expect(
      actionsFor({ mine: true, item: { ...item, status: "open", taken_over_by_name: "Nusrat" } }),
    ).toEqual(["hand_back", "solve"]);
    expect(actionsFor({ mine: false, item: { ...item, status: "needs_person" } })).toEqual([
      "take_over",
      "hand_back",
      "solve",
    ]);
  });
});
