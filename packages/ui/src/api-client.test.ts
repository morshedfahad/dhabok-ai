import { describe, expect, it } from "vitest";

import { parseEvents } from "./api-client";

describe("parseEvents", () => {
  it("reads named events and keeps an unfinished one for later", () => {
    const first = parseEvents(
      'event: start\ndata: {"id":1}\n\n: comment\n\nevent: delta\r\ndata: {"text":"শু"}\r\n\r\nevent: del',
    );
    expect(first.events).toEqual([
      { event: "start", data: { id: 1 } },
      { event: "delta", data: { text: "শু" } },
    ]);
    const second = parseEvents(`${first.rest}ta\ndata: {"text":"ভ"}\n\n`);
    expect(second.events).toEqual([{ event: "delta", data: { text: "ভ" } }]);
    expect(second.rest).toBe("");
  });

  it("skips data that isn't JSON", () => {
    expect(parseEvents("data: nope\n\n").events).toEqual([]);
  });
});
