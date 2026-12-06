import { describe, expect, it } from "vitest";

import { safePaymentUrl } from "./buy-credits";

describe("safePaymentUrl", () => {
  it("follows only secure payment pages", () => {
    expect(safePaymentUrl("https://checkout.stripe.com/c/pay/cs_test_1")).toBe(
      "https://checkout.stripe.com/c/pay/cs_test_1",
    );
    expect(safePaymentUrl("http://example.com/pay")).toBeNull();
    expect(safePaymentUrl("javascript:alert(1)")).toBeNull();
    expect(safePaymentUrl("not a url")).toBeNull();
  });
});
