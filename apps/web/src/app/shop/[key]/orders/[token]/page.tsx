import { CheckCircle2 } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { PayButton } from "@/components/shop/pay-button";
import { apiGet } from "@/lib/server-api";
import { type BuyerOrder, taka } from "@/lib/shop";

export const dynamic = "force-dynamic";

type Params = Promise<{ key: string; token: string }>;
type Search = Promise<{ payment?: string }>;

const TOKEN = /^[A-Za-z0-9_-]{20,64}$/;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("store");
  return { title: t("orderTitle"), robots: { index: false, follow: false } };
}

/** The buyer's own order page (a private link). */
export default async function BuyerOrderPage({
  params,
  searchParams,
}: {
  params: Params;
  searchParams: Search;
}) {
  const { key, token } = await params;
  const { payment } = await searchParams;
  const t = await getTranslations("store");
  const format = await getFormatter();
  const locale = await getLocale();
  const res = TOKEN.test(token) ? await apiGet<BuyerOrder>(`/public/shop-orders/${token}`) : null;
  if (!res?.ok || res.data.shop_key !== key) {
    return (
      <main className="bg-bg text-text flex min-h-dvh items-center justify-center p-6 text-center">
        <p className="text-text-muted">{t("orderMissing")}</p>
      </main>
    );
  }
  const o = res.data;
  const payable =
    o.payment_method !== "cod" && o.payment_status !== "paid" && o.status !== "cancelled";
  return (
    <main className="bg-bg text-text min-h-dvh">
      <div className="mx-auto flex max-w-2xl flex-col gap-6 px-4 py-8 sm:px-6">
        <Link
          href={`/shop/${key}`}
          className="text-primary w-fit text-sm underline-offset-4 hover:underline"
        >
          {t("backTo", { name: o.shop_name })}
        </Link>
        <div className="flex items-start gap-3">
          <CheckCircle2 aria-hidden="true" className="text-success mt-1 size-6 shrink-0" />
          <div className="flex flex-col gap-1">
            <h1 className="text-xl font-semibold">{t("orderNumber", { n: o.number })}</h1>
            <p className="text-text-muted text-sm">
              {format.dateTime(new Date(o.created_at), { dateStyle: "medium", timeStyle: "short" })}
            </p>
          </div>
        </div>
        {payment === "paid" || o.payment_status === "paid" ? (
          <Alert tone="success">{t("paid")}</Alert>
        ) : payment === "failed" || o.payment_status === "failed" ? (
          <Alert tone="danger">{t("payFailed")}</Alert>
        ) : o.payment_method === "cod" ? (
          <Alert tone="info">{t("codNote")}</Alert>
        ) : null}
        <dl className="border-border bg-surface rounded-ui grid grid-cols-2 gap-3 border p-4 text-sm">
          <dt className="text-text-muted">{t("statusLabel")}</dt>
          <dd className="font-medium">{t(`status.${o.status}`)}</dd>
          <dt className="text-text-muted">{t("payWith")}</dt>
          <dd className="font-medium">{t(`method.${o.payment_method}`)}</dd>
          {o.track_number ? (
            <>
              <dt className="text-text-muted">{t("tracking")}</dt>
              <dd className="font-medium break-all" dir="ltr">
                {o.tracking_url ? (
                  <a
                    href={o.tracking_url}
                    target="_blank"
                    rel="noreferrer"
                    className="text-primary underline-offset-4 hover:underline"
                  >
                    {o.track_number}
                  </a>
                ) : (
                  o.track_number
                )}
              </dd>
            </>
          ) : null}
        </dl>
        <ul className="border-border bg-surface rounded-ui flex flex-col gap-1 border p-4 text-sm">
          {o.items.map((i, n) => (
            <li key={n} className="flex justify-between gap-4">
              <span>
                {i.name} × {i.quantity}
              </span>
              <span>{taka(i.price, locale)}</span>
            </li>
          ))}
          <li className="text-text-muted flex justify-between gap-4">
            <span>{t("delivery")}</span>
            <span>{taka(o.delivery, locale)}</span>
          </li>
          <li className="border-border flex justify-between gap-4 border-t pt-2 font-semibold">
            <span>{t("total")}</span>
            <span>{taka(o.total, locale)}</span>
          </li>
        </ul>
        {payable ? <PayButton token={token} method={o.payment_method} /> : null}
        {o.contact_phone ? (
          <p className="text-text-muted text-sm">{t("questions", { phone: o.contact_phone })}</p>
        ) : null}
        <p className="text-text-muted text-xs">{t("keepLink")}</p>
      </div>
    </main>
  );
}
