"use client";

import { ImageOff, Minus, Plus, ShoppingBag } from "lucide-react";
import { useLocale, useTranslations } from "next-intl";
import { useRouter } from "next/navigation";
import { type FormEvent, useId, useState, useSyncExternalStore } from "react";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { cn } from "@dhabok/ui/cn";
import { TextAreaField, TextField } from "@dhabok/ui/field";
import { loose } from "@dhabok/ui/i18n-dynamic";
import {
  type Cart,
  cartLines,
  cartTotals,
  fromPoisha,
  type PaymentMethod,
  shopError,
  type Storefront as StorefrontData,
  taka,
  toPoisha,
} from "@/lib/shop";

const CART_EVENT = "dhabok-cart";

function subscribe(onChange: () => void) {
  window.addEventListener("storage", onChange);
  window.addEventListener(CART_EVENT, onChange);
  return () => {
    window.removeEventListener("storage", onChange);
    window.removeEventListener(CART_EVENT, onChange);
  };
}

function readCart(raw: string): Cart {
  try {
    const saved = JSON.parse(raw) as unknown;
    return saved && typeof saved === "object" ? (saved as Cart) : {};
  } catch {
    return {};
  }
}

/** A shop's products, the buyer's cart and checkout. */
export function Storefront({ shopKey, shop }: { shopKey: string; shop: StorefrontData }) {
  const t = useTranslations("store");
  const locale = useLocale();
  const router = useRouter();
  const id = useId();
  const storeKey = `dhabok-cart:${shopKey}`;
  // The cart is kept in the browser, per shop.
  const raw = useSyncExternalStore(
    subscribe,
    () => window.localStorage.getItem(storeKey) ?? "{}",
    () => "{}",
  );
  const cart = readCart(raw);
  const [method, setMethod] = useState<PaymentMethod>(shop.payment_methods[0] ?? "cod");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  function change(productId: string, by: number) {
    const next = { ...cart, [productId]: Math.max(0, Math.min(999, (cart[productId] ?? 0) + by)) };
    if (next[productId] === 0) delete next[productId];
    window.localStorage.setItem(storeKey, JSON.stringify(next));
    window.dispatchEvent(new Event(CART_EVENT));
  }

  const lines = cartLines(cart, shop.products);
  const totals = cartTotals(cart, shop.products, shop.delivery_fee);
  const price = (poisha: number) => taka(fromPoisha(poisha), locale);

  async function order(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const form = new FormData(e.currentTarget);
    const text = (k: string) => String(form.get(k) ?? "");
    setBusy(true);
    setError(null);
    const res = await apiCall<{ buyer_token: string }>("POST", `/public/shops/${shopKey}/orders`, {
      name: text("name"),
      phone: text("phone"),
      email: text("email") || null,
      address: text("address"),
      city: text("city").trim() || null,
      zip: text("zip").trim() || null,
      note: text("note"),
      payment_method: method,
      items: lines.map((l) => ({ product_id: l.product.id, quantity: l.quantity })),
    });
    if (!res.ok) {
      setBusy(false);
      const known = shopError(res.error.details);
      setError(
        known
          ? loose(t)(`errors.${known}`)
          : res.error.code === "rate_limited"
            ? t("errors.slowDown")
            : (res.error.details as { reason?: string } | null)?.reason === "shop_closed"
              ? t("closed")
              : t("errors.other"),
      );
      return;
    }
    window.localStorage.removeItem(storeKey);
    window.dispatchEvent(new Event(CART_EVENT));
    const orderPage = `/shop/${shopKey}/orders/${res.data.buyer_token}`;
    if (method === "cod") {
      router.push(orderPage);
      return;
    }
    const pay = await apiCall<{ redirect_url: string }>(
      "POST",
      `/public/shop-orders/${res.data.buyer_token}/pay`,
    );
    if (pay.ok) window.location.assign(pay.data.redirect_url);
    else router.push(`${orderPage}?payment=failed`);
  }

  return (
    <div className="flex flex-col gap-8 pb-28 md:pb-8">
      {!shop.open ? <Alert tone="info">{t("closed")}</Alert> : null}

      {shop.products.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <ul className="grid grid-cols-2 gap-3 sm:gap-4 md:grid-cols-3 lg:grid-cols-4">
          {shop.products.map((p) => {
            const inCart = cart[p.id] ?? 0;
            const max = p.stock ?? 999;
            return (
              <li
                key={p.id}
                className="border-border bg-surface rounded-ui flex flex-col overflow-hidden border"
              >
                {p.has_image ? (
                  // eslint-disable-next-line @next/next/no-img-element -- the shop's own picture, through the API
                  <img
                    src={`/api/v1/public/shops/${shopKey}/products/${p.id}/image`}
                    alt=""
                    loading="lazy"
                    className="bg-surface-muted aspect-square w-full object-cover"
                  />
                ) : (
                  <div className="bg-surface-muted text-text-muted grid aspect-square w-full place-items-center">
                    <ImageOff aria-hidden="true" className="size-8" />
                  </div>
                )}
                <div className="flex flex-1 flex-col gap-1 p-3">
                  <h2 className="line-clamp-2 text-sm font-semibold sm:text-base">{p.name}</h2>
                  {p.description ? (
                    <p className="text-text-muted line-clamp-2 text-xs sm:text-sm">
                      {p.description}
                    </p>
                  ) : null}
                  <p className="mt-auto pt-2 font-semibold">{taka(p.price, locale)}</p>
                  {!p.available ? (
                    <p className="text-text-muted text-sm">{t("soldOut")}</p>
                  ) : inCart === 0 ? (
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={!shop.open}
                      onClick={() => change(p.id, 1)}
                      aria-label={t("addNamed", { name: p.name })}
                    >
                      <Plus aria-hidden="true" className="size-4" />
                      {t("add")}
                    </Button>
                  ) : (
                    <div className="flex items-center justify-between gap-2">
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => change(p.id, -1)}
                        aria-label={t("lessNamed", { name: p.name })}
                      >
                        <Minus aria-hidden="true" className="size-4" />
                      </Button>
                      <span aria-live="polite" className="text-sm font-medium">
                        {t("inCart", { n: inCart })}
                      </span>
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={inCart >= max}
                        onClick={() => change(p.id, 1)}
                        aria-label={t("moreNamed", { name: p.name })}
                      >
                        <Plus aria-hidden="true" className="size-4" />
                      </Button>
                    </div>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}

      {totals.count > 0 ? (
        <section
          id="checkout"
          aria-labelledby={`${id}-checkout`}
          className="border-border bg-surface rounded-ui flex flex-col gap-4 border p-4 sm:p-6"
        >
          <h2 id={`${id}-checkout`} className="text-lg font-semibold">
            {t("checkout")}
          </h2>
          <ul className="flex flex-col gap-1 text-sm">
            {lines.map((l) => (
              <li key={l.product.id} className="flex justify-between gap-4">
                <span>
                  {l.product.name} × {l.quantity}
                </span>
                <span>
                  {taka(fromPoisha(Number(l.quantity) * toPoisha(l.product.price)), locale)}
                </span>
              </li>
            ))}
            <li className="text-text-muted flex justify-between gap-4">
              <span>{t("delivery")}</span>
              <span>{price(totals.delivery)}</span>
            </li>
            <li className="border-border flex justify-between gap-4 border-t pt-2 font-semibold">
              <span>{t("total")}</span>
              <span>{price(totals.total)}</span>
            </li>
          </ul>
          <form onSubmit={(e) => void order(e)} className="flex flex-col gap-4">
            {error ? <Alert tone="danger">{error}</Alert> : null}
            <div className="grid gap-4 sm:grid-cols-2">
              <TextField
                id={`${id}-name`}
                name="name"
                label={t("name")}
                required
                maxLength={120}
                autoComplete="name"
              />
              <TextField
                id={`${id}-phone`}
                name="phone"
                label={t("phone")}
                required
                type="tel"
                inputMode="tel"
                maxLength={40}
                autoComplete="tel"
              />
            </div>
            <TextField
              id={`${id}-email`}
              name="email"
              label={t("email")}
              hint={t("optional")}
              type="email"
              maxLength={254}
              autoComplete="email"
            />
            <TextAreaField
              id={`${id}-address`}
              name="address"
              label={t("address")}
              required
              maxLength={1000}
              rows={3}
              autoComplete="street-address"
            />
            <div className="grid gap-4 sm:grid-cols-2">
              <TextField
                id={`${id}-city`}
                name="city"
                label={t("city")}
                hint={t("optional")}
                maxLength={50}
                autoComplete="address-level2"
              />
              <TextField
                id={`${id}-zip`}
                name="zip"
                label={t("zip")}
                hint={t("optional")}
                maxLength={20}
                inputMode="numeric"
                autoComplete="postal-code"
              />
            </div>
            <TextAreaField
              id={`${id}-note`}
              name="note"
              label={t("note")}
              hint={t("optional")}
              maxLength={1000}
              rows={2}
            />
            <fieldset className="flex flex-col gap-2">
              <legend className="mb-1 text-sm font-medium">{t("payWith")}</legend>
              {shop.payment_methods.map((m) => (
                <label
                  key={m}
                  className={cn(
                    "border-border rounded-ui flex min-h-11 cursor-pointer items-center gap-3 border px-3",
                    method === m && "border-primary bg-surface-muted",
                  )}
                >
                  <input
                    type="radio"
                    name="payment"
                    value={m}
                    checked={method === m}
                    onChange={() => setMethod(m)}
                    className="accent-primary size-4"
                  />
                  <span className="text-sm">{t(`method.${m}`)}</span>
                </label>
              ))}
            </fieldset>
            <Button type="submit" disabled={busy || !shop.open} className="self-start">
              <ShoppingBag aria-hidden="true" className="size-4" />
              {busy ? t("placing") : t("placeOrder", { total: price(totals.total) })}
            </Button>
          </form>
        </section>
      ) : null}

      {totals.count > 0 ? (
        <div className="border-border bg-surface/95 fixed inset-x-0 bottom-0 z-10 flex items-center justify-between gap-4 border-t p-3 backdrop-blur-sm md:hidden">
          <span className="text-sm font-medium">
            {t("cartSummary", { n: totals.count, total: price(totals.total) })}
          </span>
          <a
            href="#checkout"
            className="bg-primary text-primary-fg rounded-ui flex h-11 items-center px-4 text-sm font-medium"
          >
            {t("checkout")}
          </a>
        </div>
      ) : null}
    </div>
  );
}
