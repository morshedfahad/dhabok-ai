"use client";

import { ImageOff, PackagePlus, Search, Send } from "lucide-react";
import { useTranslations } from "next-intl";
import { useRouter } from "next/navigation";
import { type FormEvent, useId, useState } from "react";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { loose } from "@dhabok/ui/i18n-dynamic";
import {
  type ShopOrder,
  type Supplier,
  type SupplierProduct,
  supplierError,
  taka,
  usd,
} from "@/lib/shop";

type ApiError = { code: string; details?: unknown };

function reasonOf(e: ApiError): string | undefined {
  return (e.details as { reason?: string } | null | undefined)?.reason;
}

function firstField(e: ApiError): string | undefined {
  return (e.details as { fields?: { field?: string }[] } | null)?.fields?.[0]?.field;
}

/** Connect a CJ Dropshipping account and set how prices are made. */
export function SupplierSettings({
  tenantId,
  supplier,
}: {
  tenantId: string;
  supplier: Supplier | undefined;
}) {
  const t = useTranslations("shop.dropship");
  const router = useRouter();
  const id = useId();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);

  async function save(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const f = new FormData(e.currentTarget);
    const text = (k: string) => String(f.get(k) ?? "").trim();
    setBusy(true);
    setError(null);
    setDone(null);
    const res = await apiCall("PUT", `/tenants/${tenantId}/shop/suppliers/cj`, {
      api_key: text("api_key") || null,
      usd_rate: text("usd_rate"),
      markup_percent: Number(text("markup_percent") || "0"),
      ship_to: text("ship_to") || "BD",
      keep_prices: f.get("keep_prices") === "on",
      enabled: f.get("enabled") === "on",
      auto_send: f.get("auto_send") === "on",
      auto_pay: f.get("auto_pay") === "on",
      pay_order_limit: text("pay_order_limit") || "0",
      pay_day_limit: text("pay_day_limit") || "0",
      auto_add: f.get("auto_add") === "on",
      auto_add_max_price: text("auto_add_max_price") || "0",
    });
    setBusy(false);
    if (res.ok) {
      setDone(t("saved"));
      router.refresh();
      return;
    }
    const field = firstField(res.error);
    setError(
      field === "api_key"
        ? t("keyRejected")
        : field === "usd_rate"
          ? t("badRate")
          : field === "markup_percent"
            ? t("badMarkup")
            : field === "ship_to"
              ? t("badCountry")
              : field === "pay_order_limit" ||
                  field === "pay_day_limit" ||
                  field === "auto_add_max_price"
                ? t("auto.badLimit")
                : res.error.code === "rate_limited"
                  ? t("slowDown")
                  : loose(t)(`errors.${supplierError(reasonOf(res.error))}`),
    );
  }

  return (
    <fieldset className="border-border rounded-ui flex flex-col gap-4 border p-4">
      <legend className="px-1 text-sm font-semibold">{t("cj.title")}</legend>
      <p className="text-text-muted text-sm">{t("cj.intro")}</p>
      {supplier?.last_error ? (
        <p className="text-danger text-sm">
          {loose(t)(`errors.${supplierError(supplier.last_error)}`)}
        </p>
      ) : null}
      <form onSubmit={(e) => void save(e)} noValidate className="flex flex-col gap-4">
        {error ? <Alert tone="danger">{error}</Alert> : null}
        {done ? <Alert tone="success">{done}</Alert> : null}
        <TextField
          id={`${id}-key`}
          name="api_key"
          label={t("cj.key")}
          type="password"
          autoComplete="new-password"
          dir="ltr"
          hint={supplier ? t("keySaved") : t("cj.keyHint")}
        />
        <div className="grid gap-4 sm:grid-cols-3">
          <TextField
            id={`${id}-rate`}
            name="usd_rate"
            label={t("rate")}
            hint={t("rateHint")}
            inputMode="decimal"
            defaultValue={supplier?.usd_rate ?? "122.50"}
          />
          <TextField
            id={`${id}-markup`}
            name="markup_percent"
            label={t("markup")}
            hint={t("markupHint")}
            inputMode="numeric"
            defaultValue={String(supplier?.markup_percent ?? 40)}
          />
          <TextField
            id={`${id}-to`}
            name="ship_to"
            label={t("shipTo")}
            hint={t("shipToHint")}
            maxLength={2}
            dir="ltr"
            defaultValue={supplier?.ship_to ?? "BD"}
          />
        </div>
        {(
          [
            ["keep_prices", supplier?.keep_prices ?? true, t("keepPrices"), t("keepPricesHint")],
            ["enabled", supplier?.enabled ?? true, t("enabled"), t("enabledHint")],
          ] as const
        ).map(([name, on, label, hint]) => (
          <label key={name} className="flex min-h-11 cursor-pointer items-start gap-3 text-sm">
            <input
              type="checkbox"
              role="switch"
              name={name}
              defaultChecked={on}
              className="accent-primary mt-0.5 size-5 shrink-0"
            />
            <span className="flex flex-col">
              <span className="font-medium">{label}</span>
              <span className="text-text-muted">{hint}</span>
            </span>
          </label>
        ))}
        <fieldset className="border-border flex flex-col gap-3 border-t pt-4">
          <legend className="pe-2 text-sm font-semibold">{t("auto.title")}</legend>
          <p className="text-text-muted text-sm">{t("auto.intro")}</p>
          <Switch
            name="auto_send"
            on={supplier?.auto_send ?? false}
            label={t("auto.send")}
            hint={t("auto.sendHint")}
          />
          <Switch
            name="auto_pay"
            on={supplier?.auto_pay ?? false}
            label={t("auto.pay")}
            hint={t("auto.payHint")}
          />
          <div className="grid gap-4 sm:grid-cols-2">
            <TextField
              id={`${id}-order-limit`}
              name="pay_order_limit"
              label={t("auto.orderLimit")}
              hint={t("auto.orderLimitHint")}
              inputMode="decimal"
              dir="ltr"
              defaultValue={supplier?.pay_order_limit ?? "50.00"}
            />
            <TextField
              id={`${id}-day-limit`}
              name="pay_day_limit"
              label={t("auto.dayLimit")}
              hint={t("auto.dayLimitHint")}
              inputMode="decimal"
              dir="ltr"
              defaultValue={supplier?.pay_day_limit ?? "200.00"}
            />
          </div>
          <Switch
            name="auto_add"
            on={supplier?.auto_add ?? false}
            label={t("auto.add")}
            hint={t("auto.addHint")}
          />
          <TextField
            id={`${id}-add-limit`}
            name="auto_add_max_price"
            label={t("auto.addLimit")}
            hint={t("auto.addLimitHint")}
            inputMode="decimal"
            defaultValue={supplier?.auto_add_max_price ?? "5000.00"}
          />
        </fieldset>
        <div>
          <Button type="submit" disabled={busy}>
            {busy ? t("saving") : supplier ? t("save") : t("connect")}
          </Button>
        </div>
      </form>
    </fieldset>
  );
}

function Switch({
  name,
  on,
  label,
  hint,
}: {
  name: string;
  on: boolean;
  label: string;
  hint: string;
}) {
  return (
    <label className="flex min-h-11 cursor-pointer items-start gap-3 text-sm">
      <input
        type="checkbox"
        role="switch"
        name={name}
        defaultChecked={on}
        className="accent-primary mt-0.5 size-5 shrink-0"
      />
      <span className="flex flex-col">
        <span className="font-medium">{label}</span>
        <span className="text-text-muted">{hint}</span>
      </span>
    </label>
  );
}

/** Search the supplier and add its products to the shop. */
export function SupplierFinder({ tenantId, locale }: { tenantId: string; locale: string }) {
  const t = useTranslations("shop.dropship");
  const router = useRouter();
  const id = useId();
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(1);
  const [pages, setPages] = useState(1);
  const [results, setResults] = useState<SupplierProduct[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [added, setAdded] = useState<Record<string, string>>({});
  const base = `/tenants/${tenantId}/shop/suppliers/cj`;

  function explain(e: ApiError): string {
    if (e.code === "rate_limited") return t("slowDown");
    if (e.code === "not_found") return t("errors.not_found");
    return loose(t)(`errors.${supplierError(reasonOf(e))}`);
  }

  async function search(words: string, at: number) {
    if (words.trim().length < 2) {
      setError(t("tooShort"));
      return;
    }
    setBusy("search");
    setError(null);
    const res = await apiCall<{ products: SupplierProduct[]; page: number; pages: number }>(
      "GET",
      `${base}/products?q=${encodeURIComponent(words.trim())}&page=${at}`,
    );
    setBusy(null);
    if (res.ok) {
      setResults(res.data.products);
      setPage(res.data.page);
      setPages(res.data.pages);
    } else setError(explain(res.error));
  }

  async function add(p: SupplierProduct) {
    setBusy(p.id);
    setError(null);
    const res = await apiCall<{ name: string; price: string }>("POST", `${base}/import`, {
      supplier_product_id: p.id,
    });
    setBusy(null);
    if (res.ok) {
      setAdded((a) => ({ ...a, [p.id]: res.data.price }));
      router.refresh();
    } else setError(explain(res.error));
  }

  return (
    <div className="flex flex-col gap-4">
      <form
        role="search"
        onSubmit={(e) => {
          e.preventDefault();
          void search(query, 1);
        }}
        className="flex flex-wrap items-end gap-2"
      >
        <div className="min-w-0 flex-1">
          <TextField
            id={`${id}-q`}
            name="q"
            label={t("searchLabel")}
            hint={t("searchHint")}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <Button type="submit" disabled={busy !== null}>
          <Search aria-hidden="true" className="size-4" />
          {busy === "search" ? t("searching") : t("search")}
        </Button>
      </form>
      {error ? <Alert tone="danger">{error}</Alert> : null}
      {results === null ? null : results.length === 0 ? (
        <p className="text-text-muted">{t("noResults")}</p>
      ) : (
        <>
          <ul className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3" aria-live="polite">
            {results.map((p) => (
              <li
                key={p.id}
                className="border-border rounded-ui bg-surface flex flex-col gap-2 border p-3"
              >
                {p.image_url ? (
                  // eslint-disable-next-line @next/next/no-img-element -- supplier picture through the same-origin API
                  <img
                    src={`/api/v1${base}/picture?url=${encodeURIComponent(p.image_url)}`}
                    alt=""
                    loading="lazy"
                    className="rounded-ui bg-surface-muted aspect-square w-full object-cover"
                  />
                ) : (
                  <div className="rounded-ui bg-surface-muted text-text-muted grid aspect-square w-full place-items-center">
                    <ImageOff aria-hidden="true" className="size-6" />
                  </div>
                )}
                <h3 className="line-clamp-2 text-sm font-medium">{p.name}</h3>
                <p className="text-text-muted text-xs">
                  {p.cost ? t("cost", { cost: usd(p.cost) }) : t("noCost")}
                  {p.stock !== null ? ` · ${t("stock", { n: p.stock })}` : ""}
                </p>
                {p.price_before_shipping ? (
                  <p className="text-sm">
                    {t("sellFrom", { price: taka(p.price_before_shipping, locale) })}
                  </p>
                ) : null}
                <div className="mt-auto">
                  {added[p.id] ? (
                    <p className="text-success text-sm" role="status">
                      {t("added", { price: taka(added[p.id] ?? "0", locale) })}
                    </p>
                  ) : (
                    <Button variant="outline" disabled={busy !== null} onClick={() => void add(p)}>
                      <PackagePlus aria-hidden="true" className="size-4" />
                      {busy === p.id ? t("adding") : t("add")}
                    </Button>
                  )}
                </div>
              </li>
            ))}
          </ul>
          {pages > 1 ? (
            <div className="flex items-center justify-between gap-2">
              <Button
                variant="outline"
                disabled={busy !== null || page <= 1}
                onClick={() => void search(query, page - 1)}
              >
                {t("previous")}
              </Button>
              <span className="text-text-muted text-sm">{t("page", { page, pages })}</span>
              <Button
                variant="outline"
                disabled={busy !== null || page >= pages}
                onClick={() => void search(query, page + 1)}
              >
                {t("next")}
              </Button>
            </div>
          ) : null}
        </>
      )}
    </div>
  );
}

/** Send an order's supplied products to CJ, and see how it's going. */
export function OrderSupplier({ tenantId, order }: { tenantId: string; order: ShopOrder }) {
  const t = useTranslations("shop.dropship.order");
  const te = useTranslations("shop.dropship");
  const router = useRouter();
  const id = useId();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const sent = order.supplier_order;
  const canSend =
    !sent || sent.status === "failed" || sent.status === "cancelled" || sent.status === "sending";

  async function send(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const f = new FormData(e.currentTarget);
    const text = (k: string) => String(f.get(k) ?? "").trim();
    setBusy(true);
    setError(null);
    const res = await apiCall("POST", `/tenants/${tenantId}/shop/orders/${order.id}/supplier/cj`, {
      city: text("city"),
      province: text("province") || null,
      zip: text("zip") || null,
    });
    setBusy(false);
    if (res.ok) {
      router.refresh();
      return;
    }
    const field = firstField(res.error);
    setError(
      field === "city"
        ? t("cityNeeded")
        : res.error.code === "rate_limited"
          ? te("slowDown")
          : loose(te)(`errors.${supplierError(reasonOf(res.error))}`),
    );
  }

  return (
    <div className="border-border rounded-ui flex flex-col gap-3 border p-3">
      <h3 className="text-sm font-semibold">{t("title")}</h3>
      {sent ? (
        <div className="flex flex-col gap-1 text-sm">
          <p>
            {loose(t)(`status.${sent.status}`)}
            {sent.supplier_order_id ? (
              <span className="text-text-muted" dir="ltr">
                {" "}
                · {sent.supplier_order_id}
              </span>
            ) : null}
          </p>
          {sent.amount ? (
            <p className="text-text-muted">{t("amount", { amount: usd(sent.amount) })}</p>
          ) : null}
          {sent.pay_status === "paid" || sent.pay_status === "paying" ? (
            <p className="text-success">{t("paidAuto")}</p>
          ) : sent.status === "placed" ? (
            <p className="text-text-muted">
              {sent.pay_error
                ? t("payByHand", {
                    why: loose(te)(`errors.${supplierError(sent.pay_error)}`),
                  })
                : t("payInCj")}
            </p>
          ) : null}
          {sent.track_number ? (
            <p>
              {t("tracking")}{" "}
              {sent.tracking_url ? (
                <a
                  href={sent.tracking_url}
                  target="_blank"
                  rel="noreferrer"
                  dir="ltr"
                  className="text-primary underline-offset-4 hover:underline"
                >
                  {sent.track_number}
                </a>
              ) : (
                <span dir="ltr">{sent.track_number}</span>
              )}
            </p>
          ) : null}
          {sent.error ? (
            <p className="text-danger">{loose(te)(`errors.${supplierError(sent.error)}`)}</p>
          ) : null}
        </div>
      ) : (
        <p className="text-text-muted text-sm">{t("intro", { n: order.supplied_lines ?? 0 })}</p>
      )}
      {canSend ? (
        <form onSubmit={(e) => void send(e)} noValidate className="flex flex-col gap-3">
          {error ? <Alert tone="danger">{error}</Alert> : null}
          <div className="grid gap-3 sm:grid-cols-3">
            <TextField
              id={`${id}-city`}
              name="city"
              label={t("city")}
              defaultValue={order.city ?? ""}
            />
            <TextField id={`${id}-province`} name="province" label={t("province")} />
            <TextField
              id={`${id}-zip`}
              name="zip"
              label={t("zip")}
              inputMode="numeric"
              defaultValue={order.zip ?? ""}
            />
          </div>
          <div>
            <Button type="submit" disabled={busy}>
              <Send aria-hidden="true" className="size-4" />
              {busy ? t("sending") : sent ? t("sendAgain") : t("send")}
            </Button>
          </div>
        </form>
      ) : null}
    </div>
  );
}
