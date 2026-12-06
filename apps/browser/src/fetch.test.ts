import { createServer } from "node:http";
import type { AddressInfo } from "node:net";

import { describe, expect, it } from "vitest";

import { BlockedAddress, safeFetch } from "./fetch.ts";

describe("safeFetch", () => {
  it("never connects to private addresses, even by name", async () => {
    let reached = false;
    const server = createServer((_req, res) => {
      reached = true;
      res.end("secret");
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const { port } = server.address() as AddressInfo;
    try {
      for (const host of ["127.0.0.1", "localhost"]) {
        await expect(
          safeFetch(new URL(`http://${host}:${port}/`), "GET", {}, null, 2000, 1000),
        ).rejects.toBeInstanceOf(BlockedAddress);
      }
      expect(reached).toBe(false);
    } finally {
      server.close();
    }
  });
});
