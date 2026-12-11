"use client";

import { Copy, ImagePlus, RefreshCw, Trash2 } from "lucide-react";
import { useFormatter, useTranslations } from "next-intl";
import { useRouter } from "next/navigation";
import { type FormEvent, type ReactNode, useId, useRef, useState } from "react";

import { Alert } from "@dhabok/ui/alert";
import { apiCall, apiUpload } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextAreaField, TextField } from "@dhabok/ui/field";
import { loose } from "@dhabok/ui/i18n-dynamic";
import {
  nextStatuses,
  type OrderStatus,
  type Product,
  type ShopOrder,
  type ShopSettings,
  shopError,
  type StoreConnection,
  syncError,
} from "@/lib/shop";

type ApiError = { code: string; details?: unknown };

function useExplain() {
  const t = useTranslations("shop");
  return (e: ApiError) => {
    const known = shopError(e.details);
    if (known) return loose(t)(`errors.${known}`);
    const reason = (e.details as { reason?: string } | null | undefined)?.reason;
    if (reason === "order_closed") return t("errors.order_closed");
    if (e.code === "forbidden") return t("errors.forbidden");
    return t("errors.other");
  };
}

function Toggle({
  name,
  defaultChecked,
  label,
  hint,
}: {
  name: string;
  defaultChecked: boolean;
  label: string;
  hint?: string;
}) {
  return (
    <label className="flex min-h-11 cursor-pointer items-start gap-3 text-sm">
      <input
        type="checkbox"
        role="switch"
        name={name}
        defaultChecked={defaultChecked}
        className="accent-primary mt-0.5 size-5 shrink-0"
      />
      <span className="flex flex-col">
        <span className="font-medium">{label}</span>
        {hint ? <span className="text-text-muted">{hint}</span> : null}
      </span>
    </label>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <fieldset className="border-border rounded-ui flex flex-col gap-4 border p-4">
      <legend className="px-1 text-sm font-semibold">{title}</legend>
      {children}
    </fieldset>
  );
}

/** The shop's settings and payment keys. */
export function ShopSettingsForm({
  tenantId,
  shop,
  orgName,
}: {
  tenantId: string;
  shop: ShopSettings | null;
  orgName: string;
}) {
  const t = useTranslations("shop.settings");
  const explain = useExplain();
  const router = useRouter();
  const id = useId();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  async function save(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const f = new FormData(e.currentTarget);
    const text = (k: string) => String(f.get(k) ?? "").trim();
    const on = (k: string) => f.get(k) === "on";
    setBusy(true);
    setError(null);
    setSaved(false);
    const res = await apiCall("PUT", `/tenants/${tenantId}/shop`, {
      name: text("name"),
      about: text("about"),
      open: on("open"),
      delivery_fee: text("delivery_fee"),
      contact_phone: text("contact_phone"),
      cod_enabled: on("cod"),
      sslcommerz_enabled: on("ssl"),
      sslcommerz_sandbox: on("ssl_sandbox"),
      sslcommerz_store_id: text("ssl_store") || null,
      sslcommerz_store_password: text("ssl_password") || null,
      bkash_enabled: on("bkash"),
      bkash_sandbox: on("bkash_sandbox"),
      bkash_app_key: text("bkash_key") || null,
      bkash_app_secret: text("bkash_secret") || null,
      bkash_username: text("bkash_user") || null,
      bkash_password: text("bkash_password") || null,
    });
    setBusy(false);
    if (res.ok) {
      setSaved(true);
      router.refresh();
    } else setError(explain(res.error));
  }

  const savedHint = (has: boolean) => (has ? t("secretSaved") : undefined);

  return (
    <form onSubmit={(e) => void save(e)} noValidate className="flex max-w-2xl flex-col gap-5">
      {error ? <Alert tone="danger">{error}</Alert> : null}
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <TextField
        id={`${id}-name`}
        name="name"
        label={t("name")}
        defaultValue={shop?.name ?? orgName}
        required
        maxLength={120}
      />
      <TextAreaField
        id={`${id}-about`}
        name="about"
        label={t("about")}
        defaultValue={shop?.about ?? ""}
        maxLength={2000}
        rows={3}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id={`${id}-fee`}
          name="delivery_fee"
          label={t("deliveryFee")}
          hint={t("deliveryFeeHint")}
          inputMode="decimal"
          defaultValue={shop?.delivery_fee ?? "0"}
        />
        <TextField
          id={`${id}-phone`}
          name="contact_phone"
          label={t("contactPhone")}
          type="tel"
          defaultValue={shop?.contact_phone ?? ""}
          maxLength={40}
        />
      </div>
      <Toggle
        name="open"
        defaultChecked={shop?.open ?? false}
        label={t("open")}
        hint={t("openHint")}
      />

      <Section title={t("cod")}>
        <Toggle name="cod" defaultChecked={shop?.cod_enabled ?? true} label={t("codOn")} />
      </Section>

      <Section title={t("sslcommerz")}>
        <p className="text-text-muted text-sm">{t("sslcommerzIntro")}</p>
        <Toggle
          name="ssl"
          defaultChecked={shop?.sslcommerz_enabled ?? false}
          label={t("sslcommerzOn")}
        />
        <Toggle
          name="ssl_sandbox"
          defaultChecked={shop?.sslcommerz_sandbox ?? true}
          label={t("sandbox")}
          hint={t("sandboxHint")}
        />
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            id={`${id}-ssl-store`}
            name="ssl_store"
            label={t("storeId")}
            defaultValue={shop?.sslcommerz_store_id ?? ""}
            autoComplete="off"
          />
          <TextField
            id={`${id}-ssl-pass`}
            name="ssl_password"
            label={t("storePassword")}
            type="password"
            autoComplete="new-password"
            hint={savedHint(shop?.has_sslcommerz_secret ?? false)}
          />
        </div>
      </Section>

      <Section title={t("bkash")}>
        <p className="text-text-muted text-sm">{t("bkashIntro")}</p>
        <Toggle name="bkash" defaultChecked={shop?.bkash_enabled ?? false} label={t("bkashOn")} />
        <Toggle
          name="bkash_sandbox"
          defaultChecked={shop?.bkash_sandbox ?? true}
          label={t("sandbox")}
          hint={t("sandboxHint")}
        />
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            id={`${id}-bk-key`}
            name="bkash_key"
            label={t("appKey")}
            defaultValue={shop?.bkash_app_key ?? ""}
            autoComplete="off"
          />
          <TextField
            id={`${id}-bk-secret`}
            name="bkash_secret"
            label={t("appSecret")}
            type="password"
            autoComplete="new-password"
            hint={savedHint(shop?.has_bkash_secret ?? false)}
          />
          <TextField
            id={`${id}-bk-user`}
            name="bkash_user"
            label={t("username")}
            autoComplete="off"
          />
          <TextField
            id={`${id}-bk-pass`}
            name="bkash_password"
            label={t("password")}
            type="password"
            autoComplete="new-password"
          />
        </div>
        <p className="text-text-muted text-sm">{t("bkashTogether")}</p>
      </Section>

      <Button type="submit" disabled={busy} className="self-start">
        {busy ? t("saving") : shop ? t("save") : t("create")}
      </Button>
    </form>
  );
}

/** The storefront's address, to share. */
export function StoreLink({ url }: { url: string }) {
  const t = useTranslations("shop");
  const [copied, setCopied] = useState(false);
  return (
    <div className="flex flex-wrap items-center gap-2">
      <code dir="ltr" className="bg-surface-muted rounded-ui p-2 text-sm break-all">
        {url}
      </code>
      <Button
        size="sm"
        variant="outline"
        onClick={() => {
          void navigator.clipboard.writeText(url).then(() => setCopied(true));
        }}
      >
        <Copy aria-hidden="true" className="size-4" />
        {copied ? t("copied") : t("copy")}
      </Button>
    </div>
  );
}

/** Add a product, or change one. */
export function ProductForm({
  tenantId,
  product,
  onDone,
}: {
  tenantId: string;
  product?: Product;
  onDone?: () => void;
}) {
  const t = useTranslations("shop.products");
  const explain = useExplain();
  const router = useRouter();
  const id = useId();
  const formRef = useRef<HTMLFormElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function save(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const f = new FormData(e.currentTarget);
    const text = (k: string) => String(f.get(k) ?? "").trim();
    const stock = text("stock");
    setBusy(true);
    setError(null);
    const res = await apiCall(
      product ? "PUT" : "POST",
      `/tenants/${tenantId}/shop/products${product ? `/${product.id}` : ""}`,
      {
        name: text("name"),
        description: text("description"),
        price: text("price"),
        stock: stock === "" ? null : Number(stock),
        active: f.get("active") === "on",
      },
    );
    setBusy(false);
    if (res.ok) {
      if (!product) formRef.current?.reset();
      onDone?.();
      router.refresh();
    } else setError(explain(res.error));
  }

  return (
    <form ref={formRef} onSubmit={(e) => void save(e)} noValidate className="flex flex-col gap-4">
      {error ? <Alert tone="danger">{error}</Alert> : null}
      <TextField
        id={`${id}-name`}
        name="name"
        label={t("name")}
        defaultValue={product?.name ?? ""}
        required
        maxLength={200}
      />
      <TextAreaField
        id={`${id}-desc`}
        name="description"
        label={t("description")}
        defaultValue={product?.description ?? ""}
        maxLength={5000}
        rows={3}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id={`${id}-price`}
          name="price"
          label={t("price")}
          inputMode="decimal"
          defaultValue={product?.price ?? ""}
          required
        />
        <TextField
          id={`${id}-stock`}
          name="stock"
          label={t("stock")}
          hint={t("stockHint")}
          inputMode="numeric"
          defaultValue={product?.stock?.toString() ?? ""}
        />
      </div>
      <Toggle
        name="active"
        defaultChecked={product?.active ?? true}
        label={t("active")}
        hint={t("activeHint")}
      />
      <Button type="submit" disabled={busy} className="self-start">
        {busy ? t("saving") : product ? t("save") : t("add")}
      </Button>
    </form>
  );
}

/** A product's picture and removal. */
export function ProductActions({ tenantId, product }: { tenantId: string; product: Product }) {
  const t = useTranslations("shop.products");
  const explain = useExplain();
  const router = useRouter();
  const fileRef = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState<null | "image" | "delete">(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);

  async function upload(file: File | undefined) {
    if (!file) return;
    setBusy("image");
    setError(null);
    const res = await apiUpload(
      "PUT",
      `/tenants/${tenantId}/shop/products/${product.id}/image`,
      file,
    );
    setBusy(null);
    if (fileRef.current) fileRef.current.value = "";
    if (res.ok) router.refresh();
    else setError(explain(res.error));
  }

  async function remove() {
    if (!window.confirm(t("confirmDelete", { name: product.name }))) return;
    setBusy("delete");
    const res = await apiCall("DELETE", `/tenants/${tenantId}/shop/products/${product.id}`);
    setBusy(null);
    if (res.ok) router.refresh();
    else setError(explain(res.error));
  }

  return (
    <div className="flex flex-col gap-3">
      {error ? <Alert tone="danger">{error}</Alert> : null}
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          variant="outline"
          aria-expanded={editing}
          onClick={() => setEditing(!editing)}
        >
          {t("edit")}
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={busy !== null}
          onClick={() => fileRef.current?.click()}
        >
          <ImagePlus aria-hidden="true" className="size-4" />
          {busy === "image"
            ? t("uploading")
            : product.has_image
              ? t("changePicture")
              : t("addPicture")}
        </Button>
        <input
          ref={fileRef}
          type="file"
          accept="image/png,image/jpeg"
          className="sr-only"
          tabIndex={-1}
          aria-label={t("addPicture")}
          onChange={(e) => void upload(e.target.files?.[0])}
        />
        <Button size="sm" variant="outline" disabled={busy !== null} onClick={() => void remove()}>
          <Trash2 aria-hidden="true" className="size-4" />
          {t("delete")}
        </Button>
      </div>
      {editing ? (
        <ProductForm tenantId={tenantId} product={product} onDone={() => setEditing(false)} />
      ) : null}
    </div>
  );
}

/** Move an order along; mark cash received. */
export function OrderActions({ tenantId, order }: { tenantId: string; order: ShopOrder }) {
  const t = useTranslations("shop.orders");
  const explain = useExplain();
  const router = useRouter();
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function send(key: string, body: { status?: OrderStatus; paid?: boolean }) {
    if (body.status === "cancelled" && !window.confirm(t("confirmCancel", { n: order.number })))
      return;
    setBusy(key);
    setError(null);
    const res = await apiCall("PUT", `/tenants/${tenantId}/shop/orders/${order.id}`, body);
    setBusy(null);
    if (res.ok) router.refresh();
    else setError(explain(res.error));
  }

  const steps = nextStatuses(order.status);
  const cash =
    order.payment_method === "cod" &&
    order.payment_status !== "paid" &&
    order.status !== "cancelled";
  if (steps.length === 0 && !cash) return null;
  return (
    <div className="flex flex-col gap-2">
      {error ? <Alert tone="danger">{error}</Alert> : null}
      <div className="flex flex-wrap gap-2">
        {steps.map((s) => (
          <Button
            key={s}
            size="sm"
            variant={s === "cancelled" ? "outline" : "primary"}
            disabled={busy !== null}
            onClick={() => void send(s, { status: s })}
          >
            {loose(t)(`to.${s}`)}
          </Button>
        ))}
        {cash ? (
          <Button
            size="sm"
            variant="outline"
            disabled={busy !== null}
            onClick={() => void send("paid", { paid: true })}
          >
            {t("cashReceived")}
          </Button>
        ) : null}
      </div>
    </div>
  );
}

/** A Shopify or WooCommerce store kept in step with the shop. */
export function StoreSync({
  tenantId,
  provider,
  connection,
}: {
  tenantId: string;
  provider: "shopify" | "woocommerce";
  connection: StoreConnection | undefined;
}) {
  const t = useTranslations("shop.sync");
  const format = useFormatter();
  const explain = useExplain();
  const router = useRouter();
  const id = useId();
  const [busy, setBusy] = useState<null | "save" | "sync">(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const path = `/tenants/${tenantId}/shop/connections/${provider}`;

  async function save(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const f = new FormData(e.currentTarget);
    const text = (k: string) => String(f.get(k) ?? "").trim();
    setBusy("save");
    setError(null);
    setDone(null);
    const res = await apiCall("PUT", path, {
      store_url: text("store_url"),
      api_key: text("api_key") || null,
      secret: text("secret") || null,
      enabled: f.get("enabled") === "on",
    });
    setBusy(null);
    if (res.ok) {
      setDone(t("saved"));
      router.refresh();
    } else {
      const field = (res.error.details as { fields?: { field?: string }[] } | null)?.fields?.[0]
        ?.field;
      setError(
        field === "store_url"
          ? loose(t)(`badAddress.${provider}`)
          : field === "secret" || field === "api_key"
            ? t("keysNeeded")
            : explain(res.error),
      );
    }
  }

  async function sync() {
    setBusy("sync");
    setError(null);
    setDone(null);
    const res = await apiCall<{ products: number }>("POST", `${path}/sync`);
    setBusy(null);
    if (res.ok) setDone(t("synced", { n: res.data.products }));
    else {
      const reason = (res.error.details as { reason?: string } | null)?.reason;
      setError(
        res.error.code === "rate_limited" ? t("slowDown") : loose(t)(`errors.${syncError(reason)}`),
      );
    }
    router.refresh();
  }

  return (
    <Section title={loose(t)(`${provider}.title`)}>
      <p className="text-text-muted text-sm">{loose(t)(`${provider}.intro`)}</p>
      {connection ? (
        <p className={connection.last_error ? "text-danger text-sm" : "text-text-muted text-sm"}>
          {connection.last_error
            ? loose(t)(`errors.${syncError(connection.last_error)}`)
            : connection.last_synced_at
              ? t("lastSync", {
                  when: format.dateTime(new Date(connection.last_synced_at), {
                    dateStyle: "medium",
                    timeStyle: "short",
                  }),
                  n: connection.products_seen,
                })
              : t("waiting")}
        </p>
      ) : null}
      <form onSubmit={(e) => void save(e)} noValidate className="flex flex-col gap-4">
        {error ? <Alert tone="danger">{error}</Alert> : null}
        {done ? <Alert tone="success">{done}</Alert> : null}
        <TextField
          id={`${id}-url`}
          name="store_url"
          label={loose(t)(`${provider}.address`)}
          hint={loose(t)(`${provider}.addressHint`)}
          defaultValue={connection?.store_url ?? ""}
          dir="ltr"
          autoComplete="off"
        />
        {provider === "woocommerce" ? (
          <TextField
            id={`${id}-key`}
            name="api_key"
            label={t("woocommerce.key")}
            defaultValue={connection?.api_key ?? ""}
            dir="ltr"
            autoComplete="off"
          />
        ) : null}
        <TextField
          id={`${id}-secret`}
          name="secret"
          label={loose(t)(`${provider}.secret`)}
          type="password"
          autoComplete="new-password"
          hint={connection ? t("secretSaved") : undefined}
        />
        <Toggle
          name="enabled"
          defaultChecked={connection?.enabled ?? true}
          label={t("enabled")}
          hint={t("enabledHint")}
        />
        <div className="flex flex-wrap gap-2">
          <Button type="submit" disabled={busy !== null}>
            {busy === "save" ? t("saving") : connection ? t("save") : t("connect")}
          </Button>
          {connection ? (
            <Button variant="outline" disabled={busy !== null} onClick={() => void sync()}>
              <RefreshCw aria-hidden="true" className="size-4" />
              {busy === "sync" ? t("syncing") : t("syncNow")}
            </Button>
          ) : null}
        </div>
      </form>
    </Section>
  );
}
