import { ExternalLink, ImageOff, Package, Truck } from "lucide-react";
import type { Metadata } from "next";
import { headers } from "next/headers";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { cn } from "@dhabok/ui/cn";
import { loose } from "@dhabok/ui/i18n-dynamic";
import {
  OrderActions,
  ProductActions,
  ProductForm,
  ShopSettingsForm,
  StoreLink,
  StoreSync,
} from "@/components/shop/shop-forms";
import { OrderSupplier, SupplierFinder, SupplierSettings } from "@/components/shop/dropship";
import { apiGet } from "@/lib/server-api";
import {
  pickShopTab,
  SHOP_TABS,
  type ShopOrder,
  type ShopPageData,
  supplierError,
  taka,
  usd,
} from "@/lib/shop";
import type { TenantView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("shop");
  return { title: t("title") };
}

function one(v: string | string[] | undefined): string {
  return Array.isArray(v) ? (v[0] ?? "") : (v ?? "");
}

async function siteOrigin(): Promise<string> {
  const h = await headers();
  const host = h.get("x-forwarded-host") ?? h.get("host") ?? "";
  const local = host.startsWith("localhost") || host.startsWith("127.0.0.1");
  return `${local ? "http" : "https"}://${host}`;
}

const STATUS_TONE: Record<string, string> = {
  new: "bg-[#FBF8BE] text-[#14171F]",
  confirmed: "bg-surface-muted text-text",
  shipped: "bg-surface-muted text-text",
  delivered: "bg-success-bg text-success",
  cancelled: "bg-surface-muted text-text-muted",
};

export default async function ShopOrgPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const { tenantId } = await params;
  const query = await searchParams;
  const t = loose(await getTranslations("shop"));
  const format = await getFormatter();
  const locale = await getLocale();
  const base = `/orgs/${tenantId}/shop`;
  const [page, org] = await Promise.all([
    apiGet<ShopPageData>(`/tenants/${tenantId}/shop`),
    apiGet<TenantView>(`/tenants/${tenantId}`),
  ]);

  const header = (
    <div className="flex flex-col gap-2">
      <h1 className="text-xl font-semibold">{t("title")}</h1>
      <p className="text-text-muted max-w-prose">{t("intro")}</p>
    </div>
  );
  if (!page.ok) {
    return (
      <div className="flex flex-col gap-6">
        {header}
        <Alert tone={page.error.code === "module_not_enabled" ? "info" : "danger"}>
          {page.error.code === "module_not_enabled"
            ? t("notEnabled")
            : page.error.code === "forbidden"
              ? t("notAllowed")
              : t("unavailable")}
        </Alert>
      </div>
    );
  }
  const data = page.data;
  const { rights, shop } = data;
  const tab = shop ? pickShopTab(one(query.tab)) : "settings";
  const orders =
    tab === "orders"
      ? await apiGet<{ orders: ShopOrder[] }>(`/tenants/${tenantId}/shop/orders`)
      : null;
  const storeUrl = shop ? `${await siteOrigin()}/shop/${shop.public_key}` : "";
  const when = (iso: string) =>
    format.dateTime(new Date(iso), { dateStyle: "medium", timeStyle: "short" });

  return (
    <div className="flex flex-col gap-6">
      {header}

      {shop ? (
        <Card className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-lg font-semibold">{t("storefront")}</h2>
            <span
              className={cn(
                "rounded-full px-2.5 py-0.5 text-xs font-medium",
                shop.open ? "bg-success-bg text-success" : "bg-surface-muted text-text-muted",
              )}
            >
              {shop.open ? t("isOpen") : t("isClosed")}
            </span>
          </div>
          <p className="text-text-muted text-sm">{t("storefrontHint")}</p>
          <StoreLink url={storeUrl} />
          <a
            href={storeUrl}
            target="_blank"
            rel="noreferrer"
            className="text-primary flex w-fit items-center gap-1 text-sm underline-offset-4 hover:underline"
          >
            {t("openStorefront")}
            <ExternalLink aria-hidden="true" className="size-4" />
          </a>
        </Card>
      ) : (
        <Alert tone="info">{rights.manage ? t("setUpFirst") : t("notSetUp")}</Alert>
      )}

      {shop ? (
        <nav aria-label={t("sections")} className="-mx-4 overflow-x-auto px-4 md:mx-0 md:px-0">
          <ul className="bg-surface-muted rounded-ui flex w-max gap-1 p-1">
            {SHOP_TABS.map((k) => (
              <li key={k}>
                <Link
                  href={`${base}?tab=${k}`}
                  aria-current={tab === k ? "page" : undefined}
                  className={cn(
                    "rounded-ui text-text-muted hover:text-text flex h-10 items-center gap-2 px-4 text-sm font-medium whitespace-nowrap transition-colors",
                    tab === k && "bg-surface text-text shadow-sm",
                  )}
                >
                  {t(`tabs.${k}`)}
                  {k === "orders" && data.new_orders > 0 ? (
                    <span className="bg-primary text-primary-fg grid h-5 min-w-5 place-items-center rounded-full px-1 text-xs">
                      {data.new_orders}
                    </span>
                  ) : null}
                </Link>
              </li>
            ))}
          </ul>
        </nav>
      ) : null}

      {tab === "orders" ? (
        !orders?.ok ? (
          <Alert tone="danger">{t("unavailable")}</Alert>
        ) : orders.data.orders.length === 0 ? (
          <p className="text-text-muted">{t("orders.empty")}</p>
        ) : (
          <ul className="flex flex-col gap-4">
            {orders.data.orders.map((o) => (
              <li key={o.id}>
                <Card className="flex flex-col gap-3">
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="flex flex-col">
                      <h2 className="font-semibold">{t("orders.number", { n: o.number })}</h2>
                      <p className="text-text-muted text-sm">{when(o.created_at)}</p>
                    </div>
                    <div className="flex flex-wrap gap-2">
                      <span
                        className={cn(
                          "rounded-full px-2.5 py-0.5 text-xs font-medium",
                          STATUS_TONE[o.status],
                        )}
                      >
                        {t(`orders.status.${o.status}`)}
                      </span>
                      <span
                        className={cn(
                          "rounded-full px-2.5 py-0.5 text-xs font-medium",
                          o.payment_status === "paid"
                            ? "bg-success-bg text-success"
                            : o.payment_status === "failed"
                              ? "bg-danger-bg text-danger"
                              : "bg-surface-muted text-text",
                        )}
                      >
                        {t(`orders.payment.${o.payment_status}`)} ·{" "}
                        {t(`orders.method.${o.payment_method}`)}
                      </span>
                    </div>
                  </div>
                  <div className="grid gap-4 text-sm md:grid-cols-2">
                    <div className="flex flex-col gap-1">
                      <p className="font-medium">{o.buyer_name}</p>
                      <a
                        href={`tel:${o.buyer_phone.replace(/[^\d+]/g, "")}`}
                        className="text-primary w-fit underline-offset-4 hover:underline"
                      >
                        {o.buyer_phone}
                      </a>
                      {o.buyer_email ? <p className="text-text-muted">{o.buyer_email}</p> : null}
                      <p className="whitespace-pre-line">{o.address}</p>
                      {o.note ? (
                        <p className="text-text-muted whitespace-pre-line">“{o.note}”</p>
                      ) : null}
                    </div>
                    <ul className="flex flex-col gap-1">
                      {o.items.map((i, n) => (
                        <li key={n} className="flex justify-between gap-4">
                          <span>
                            {i.name} × {i.quantity}
                          </span>
                          <span>{taka(i.price, locale)}</span>
                        </li>
                      ))}
                      <li className="text-text-muted flex justify-between gap-4">
                        <span>{t("orders.delivery")}</span>
                        <span>{taka(o.delivery, locale)}</span>
                      </li>
                      <li className="border-border flex justify-between gap-4 border-t pt-1 font-semibold">
                        <span>{t("orders.total")}</span>
                        <span>{taka(o.total, locale)}</span>
                      </li>
                    </ul>
                  </div>
                  {rights.manage && (o.supplied_lines ?? 0) > 0 ? (
                    <OrderSupplier tenantId={tenantId} order={o} />
                  ) : null}
                  {rights.orders ? <OrderActions tenantId={tenantId} order={o} /> : null}
                </Card>
              </li>
            ))}
          </ul>
        )
      ) : null}

      {tab === "products" ? (
        <div className="flex flex-col gap-4">
          {rights.manage ? (
            <Card>
              <h2 className="mb-4 text-lg font-semibold">{t("products.addTitle")}</h2>
              <ProductForm tenantId={tenantId} />
            </Card>
          ) : null}
          {data.products.length === 0 ? (
            <p className="text-text-muted">{t("products.empty")}</p>
          ) : (
            <ul className="flex flex-col gap-4">
              {data.products.map((p) => (
                <li key={p.id}>
                  <Card className="flex flex-col gap-3">
                    <div className="flex gap-4">
                      {p.has_image ? (
                        // eslint-disable-next-line @next/next/no-img-element -- private picture through the same-origin API
                        <img
                          src={`/api/v1/tenants/${tenantId}/shop/products/${p.id}/image?v=${encodeURIComponent(p.updated_at)}`}
                          alt=""
                          className="rounded-ui bg-surface-muted size-20 shrink-0 object-cover"
                        />
                      ) : (
                        <div className="rounded-ui bg-surface-muted text-text-muted grid size-20 shrink-0 place-items-center">
                          <ImageOff aria-hidden="true" className="size-6" />
                        </div>
                      )}
                      <div className="flex min-w-0 flex-col gap-1">
                        <h2 className="font-semibold">{p.name}</h2>
                        <p className="text-sm">
                          {taka(p.price, locale)}
                          {" · "}
                          {p.stock === null
                            ? t("products.notCounted")
                            : t("products.left", { n: p.stock })}
                        </p>
                        {!p.active ? (
                          <p className="text-text-muted text-sm">{t("products.hidden")}</p>
                        ) : null}
                        {p.supply ? (
                          <p className="text-text-muted flex items-start gap-1 text-sm">
                            <Truck aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
                            <span>
                              {t("dropship.supplied", {
                                cost: usd(p.supply.cost),
                                shipping: usd(p.supply.shipping),
                                method: p.supply.logistic_name,
                                days: p.supply.shipping_days || "?",
                              })}
                              {p.supply.last_error ? (
                                <span className="text-danger block">
                                  {t(`dropship.errors.${supplierError(p.supply.last_error)}`)}
                                </span>
                              ) : null}
                            </span>
                          </p>
                        ) : null}
                        {p.source !== "dhabok" ? (
                          <p className="text-text-muted flex items-center gap-1 text-sm">
                            <Package aria-hidden="true" className="size-4" />
                            {t("products.from", { source: t(`products.source.${p.source}`) })}
                          </p>
                        ) : null}
                      </div>
                    </div>
                    {rights.manage ? <ProductActions tenantId={tenantId} product={p} /> : null}
                  </Card>
                </li>
              ))}
            </ul>
          )}
        </div>
      ) : null}

      {tab === "dropship" ? (
        rights.manage ? (
          <div className="flex flex-col gap-4">
            <Card className="flex flex-col gap-2">
              <h2 className="text-lg font-semibold">{t("dropship.title")}</h2>
              <p className="text-text-muted max-w-prose text-sm">{t("dropship.intro")}</p>
            </Card>
            {data.suppliers.some((x) => x.provider === "cj" && x.enabled) ? (
              <Card>
                <SupplierFinder tenantId={tenantId} locale={locale} />
              </Card>
            ) : (
              <Alert tone="info">{t("dropship.connectFirst")}</Alert>
            )}
            <Card className="max-w-2xl">
              <SupplierSettings
                tenantId={tenantId}
                supplier={data.suppliers.find((x) => x.provider === "cj")}
              />
            </Card>
          </div>
        ) : (
          <Alert tone="info">{t("settingsOwnersOnly")}</Alert>
        )
      ) : null}

      {tab === "settings" ? (
        rights.manage ? (
          <div className="flex flex-col gap-4">
            <Card>
              <ShopSettingsForm
                tenantId={tenantId}
                shop={shop}
                orgName={org.ok ? org.data.name : ""}
              />
            </Card>
            {shop ? (
              <Card className="flex max-w-2xl flex-col gap-4">
                <h2 className="text-lg font-semibold">{t("sync.title")}</h2>
                <p className="text-text-muted text-sm">{t("sync.intro")}</p>
                {(["shopify", "woocommerce"] as const).map((p) => (
                  <StoreSync
                    key={p}
                    tenantId={tenantId}
                    provider={p}
                    connection={data.connections.find((c) => c.provider === p)}
                  />
                ))}
              </Card>
            ) : null}
          </div>
        ) : (
          <Alert tone="info">{t("settingsOwnersOnly")}</Alert>
        )
      ) : null}
    </div>
  );
}
