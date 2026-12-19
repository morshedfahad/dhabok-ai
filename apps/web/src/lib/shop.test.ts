import { describe, expect, it } from "vitest";

import {
  cartLines,
  cartTotals,
  fromPoisha,
  nextStatuses,
  pickShopTab,
  shopError,
  supplierError,
  syncError,
  taka,
  toPoisha,
  type PublicProduct,
  usd,
} from "./shop";

const product = (id: string, price: string, stock: number | null = null): PublicProduct => ({
  id,
  name: id,
  description: "",
  price,
  available: stock === null || stock > 0,
  stock,
  has_image: false,
});

describe("shop helpers", () => {
  it("explains supplier failures", () => {
    expect(supplierError("no_shipping")).toBe("no_shipping");
    expect(supplierError("something_new")).toBe("other");
    expect(supplierError(null)).toBe("other");
    expect(usd("3.25")).toBe("$3.25");
  });

  it("has a dropshipping tab", () => {
    expect(pickShopTab("dropship")).toBe("dropship");
  });

  it("converts prices exactly", () => {
    expect(toPoisha("120.50")).toBe(12_050);
    expect(toPoisha("120.5")).toBe(12_050);
    expect(toPoisha("60")).toBe(6_000);
    expect(toPoisha("abc")).toBe(0);
    expect(fromPoisha(80_100)).toBe("801.00");
    expect(taka("500.00", "en")).toBe("৳500");
    expect(taka("120.50", "en")).toBe("৳120.50");
    expect(taka("1500", "bn-BD")).toBe("৳১,৫০০");
  });

  it("totals a cart within stock", () => {
    const products = [
      product("shirt", "500", 2),
      product("cap", "120.50"),
      product("gone", "10", 0),
    ];
    const cart = { shirt: 3, cap: 2, gone: 1, unknown: 4 };
    expect(cartLines(cart, products).map((l) => [l.product.id, l.quantity])).toEqual([
      ["shirt", 2],
      ["cap", 2],
    ]);
    expect(cartTotals(cart, products, "60")).toEqual({
      subtotal: 124_100,
      delivery: 6_000,
      total: 130_100,
      count: 4,
    });
    expect(cartTotals({}, products, "60").total).toBe(0);
  });

  it("knows the order steps, tabs and errors", () => {
    expect(nextStatuses("new")).toEqual(["confirmed", "cancelled"]);
    expect(nextStatuses("delivered")).toEqual([]);
    expect(pickShopTab("settings")).toBe("settings");
    expect(pickShopTab("nope")).toBe("orders");
    expect(shopError({ fields: [{ field: "items", code: "unavailable" }] })).toBe(
      "items_unavailable",
    );
    expect(shopError(null)).toBeNull();
    expect(syncError("credentials_rejected")).toBe("credentials_rejected");
    expect(syncError("weird")).toBe("other");
  });
});
