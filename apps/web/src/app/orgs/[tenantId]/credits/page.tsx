import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import { BuyCredits } from "@/components/credits/buy-credits";
import { OrderList } from "@/components/credits/order-list";
import { apiGet } from "@/lib/server-api";
import type { CreditSummary, PaymentOrder, PurchaseOptions } from "@/lib/types";

export const dynamic = "force-dynamic";

const PAGE = 50;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("credits");
  return { title: t("title") };
}

export default async function CreditsPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<{ page?: string | string[] }>;
}) {
  const { tenantId } = await params;
  const { page: rawPage } = await searchParams;
  const page = Math.max(1, Math.min(10_000, Number.parseInt(String(rawPage ?? "1"), 10) || 1));
  const t = await getTranslations("credits");
  const format = await getFormatter();
  const [res, options, orders] = await Promise.all([
    apiGet<CreditSummary>(`/tenants/${tenantId}/credits?limit=${PAGE}&offset=${(page - 1) * PAGE}`),
    apiGet<PurchaseOptions>(`/tenants/${tenantId}/billing/purchase-options`),
    apiGet<PaymentOrder[]>(`/tenants/${tenantId}/payment-orders`),
  ]);
  const canBuy =
    options.ok &&
    options.data.can_buy &&
    options.data.packs.length > 0 &&
    options.data.providers.length > 0;
  const credits = (v: string) => format.number(Number(v), { maximumFractionDigits: 4 });
  const here = `/orgs/${tenantId}/credits`;

  return (
    <div className="flex flex-col gap-4">
      <h1 id="credits-title" className="text-xl font-semibold">
        {t("title")}
      </h1>
      <p className="text-text-muted max-w-prose">{t("intro")}</p>
      {!res.ok ? (
        <Alert tone={res.error.status === 403 ? "info" : "danger"}>
          {res.error.status === 403 ? t("forbidden") : t("unavailable")}
        </Alert>
      ) : (
        <>
          <div className="grid gap-4 sm:grid-cols-2">
            <Card>
              <p className="text-text-muted text-sm">{t("balance")}</p>
              <p className="text-2xl font-semibold" data-testid="credit-balance">
                {credits(res.data.balance)}
              </p>
            </Card>
            <Card>
              <p className="text-text-muted text-sm">{t("used30")}</p>
              <p className="text-2xl font-semibold">{credits(res.data.used_last_30_days)}</p>
            </Card>
          </div>
          {Number(res.data.balance) <= 0 ? (
            <Alert tone="info">{canBuy ? t("emptyBuy") : t("empty")}</Alert>
          ) : null}
          {canBuy && options.ok ? (
            <section aria-labelledby="buy-title" className="flex flex-col gap-3">
              <h2 id="buy-title" className="text-lg font-semibold">
                {t("buy.title")}
              </h2>
              <Card>
                <BuyCredits tenantId={tenantId} options={options.data} />
              </Card>
            </section>
          ) : null}
          {orders.ok && orders.data.length > 0 ? (
            <section aria-labelledby="orders-title" className="flex flex-col gap-3">
              <h2 id="orders-title" className="text-lg font-semibold">
                {t("orders.title")}
              </h2>
              <OrderList orders={orders.data.slice(0, 10)} />
            </section>
          ) : null}
          <h2 id="history-title" className="text-lg font-semibold">
            {t("history")}
          </h2>
          {res.data.entries.length === 0 ? (
            <p className="text-text-muted">{t("noEntries")}</p>
          ) : (
            <ScrollRegion labelledBy="history-title">
              <table className="w-full min-w-[36rem] text-left">
                <thead className="bg-surface-muted text-text-muted text-sm">
                  <tr>
                    <th scope="col" className="px-4 py-3 font-medium">
                      {t("when")}
                    </th>
                    <th scope="col" className="px-4 py-3 font-medium">
                      {t("what")}
                    </th>
                    <th scope="col" className="px-4 py-3 text-end font-medium">
                      {t("amount")}
                    </th>
                    <th scope="col" className="px-4 py-3 text-end font-medium">
                      {t("after")}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {res.data.entries.map((e) => (
                    <tr key={e.id} className="border-border border-t align-top text-sm">
                      <td className="px-4 py-3 whitespace-nowrap">
                        {format.dateTime(new Date(e.created_at), {
                          dateStyle: "medium",
                          timeStyle: "short",
                        })}
                      </td>
                      <td className="px-4 py-3 break-words">
                        {t(`kind.${kindKey(e.kind)}`)}
                        {e.kind === "usage" && e.user_name ? ` · ${e.user_name}` : ""}
                        {e.reason ? <span className="text-text-muted"> · {e.reason}</span> : null}
                      </td>
                      <td
                        className={`px-4 py-3 text-end whitespace-nowrap ${
                          Number(e.amount) > 0 ? "text-success" : ""
                        }`}
                      >
                        {Number(e.amount) > 0 ? "+" : ""}
                        {credits(e.amount)}
                      </td>
                      <td className="px-4 py-3 text-end whitespace-nowrap">
                        {credits(e.balance_after)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </ScrollRegion>
          )}
          {res.data.total > PAGE ? (
            <nav aria-label={t("pages")} className="flex gap-4 text-sm">
              {page > 1 ? (
                <Link
                  href={page === 2 ? here : `${here}?page=${page - 1}`}
                  className="text-primary underline-offset-4 hover:underline"
                >
                  {t("newer")}
                </Link>
              ) : null}
              {page * PAGE < res.data.total ? (
                <Link
                  href={`${here}?page=${page + 1}`}
                  className="text-primary underline-offset-4 hover:underline"
                >
                  {t("older")}
                </Link>
              ) : null}
            </nav>
          ) : null}
        </>
      )}
    </div>
  );
}

const KINDS = ["starting", "grant", "adjustment", "usage", "purchase"] as const;

function kindKey(kind: string): (typeof KINDS)[number] | "other" {
  return KINDS.find((k) => k === kind) ?? "other";
}
