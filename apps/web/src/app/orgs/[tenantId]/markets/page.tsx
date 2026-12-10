import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import {
  AlertForm,
  MarketButton,
  ResearchButton,
  TradeForm,
  WatchForm,
} from "@/components/markets/market-actions";
import { holdingValue, pickMarket, trend } from "@/lib/markets";
import { apiGet } from "@/lib/server-api";
import { getSite } from "@/lib/site";
import type {
  MarketView,
  PracticeView,
  PriceAlertView,
  WatchItem,
  WorkspaceView,
} from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("markets");
  return { title: t("title") };
}

function one(v: string | string[] | undefined): string {
  return Array.isArray(v) ? (v[0] ?? "") : (v ?? "");
}

export default async function MarketsPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const { tenantId } = await params;
  const query = await searchParams;
  const t = await getTranslations("markets");
  const format = await getFormatter();
  const locale = await getLocale();
  const site = await getSite();
  const base = `/orgs/${tenantId}/markets`;
  const [markets, workspaces] = await Promise.all([
    apiGet<MarketView[]>(`/tenants/${tenantId}/markets`),
    apiGet<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`),
  ]);

  const header = (
    <div className="flex flex-col gap-2">
      <h1 className="text-xl font-semibold">{t("title")}</h1>
      <p className="text-text-muted max-w-prose">{t("intro")}</p>
    </div>
  );
  if (!markets.ok) {
    return (
      <div className="flex flex-col gap-6">
        {header}
        <Alert tone={markets.error.code === "module_not_enabled" ? "info" : "danger"}>
          {markets.error.code === "module_not_enabled" ? t("notEnabled") : t("unavailable")}
        </Alert>
      </div>
    );
  }
  const market = pickMarket(markets.data, one(query.m));
  if (!market) {
    return (
      <div className="flex flex-col gap-6">
        {header}
        <Alert tone="info">{t("noMarkets")}</Alert>
      </div>
    );
  }
  const current = markets.data.find((m) => m.market === market);
  const name = (m: MarketView) => pickText(m.name, locale, site.defaultLanguage);
  const marketName = current ? name(current) : market;
  const path = `/tenants/${tenantId}/markets/${market}`;
  const [watch, alerts, practice] = await Promise.all([
    apiGet<WatchItem[]>(`${path}/watchlist`),
    apiGet<PriceAlertView[]>(`${path}/alerts`),
    apiGet<PracticeView>(`${path}/practice`),
  ]);
  const all = workspaces.ok ? workspaces.data : [];
  const main = all.find((w) => w.is_default) ?? all[0];
  const currency = current?.currency ?? "USD";
  const money = (v: string | number) =>
    format.number(Number(v), { style: "currency", currency, maximumFractionDigits: 2 });
  const plain = (v: string) => format.number(Number(v), { maximumFractionDigits: 4 });
  const items = watch.ok ? watch.data : [];
  const symbols = items.map((i) => i.symbol);
  const priceOf = (symbol: string) => items.find((i) => i.symbol === symbol)?.quote?.price;
  const holdings = practice.ok ? practice.data.holdings : [];
  const invested = holdings.reduce(
    (n, h) => n + (holdingValue(h.quantity, priceOf(h.symbol)) ?? 0),
    0,
  );
  const changeClass = { up: "text-success", down: "text-danger", flat: "text-text-muted" } as const;
  const arrow = { up: "▲", down: "▼", flat: "" } as const;

  return (
    <div className="flex flex-col gap-6">
      {header}
      <Alert tone="info">{t("disclaimer")}</Alert>

      {markets.data.length > 1 ? (
        <nav aria-label={t("chooseMarket")} className="flex flex-wrap gap-2">
          {markets.data.map((m) => (
            <Link
              key={m.market}
              href={`${base}?m=${m.market}`}
              aria-current={m.market === market ? "page" : undefined}
              className={`rounded-ui min-h-11 border px-3 py-2 text-sm ${
                m.market === market
                  ? "border-primary bg-primary text-primary-fg"
                  : "border-border hover:bg-surface-muted"
              }`}
            >
              {name(m)}
            </Link>
          ))}
        </nav>
      ) : null}

      <section aria-labelledby="watch-title" className="flex flex-col gap-3">
        <h2 id="watch-title" className="text-lg font-semibold">
          {t("watchlist", { market: marketName })}
        </h2>
        {!watch.ok ? (
          <Alert tone="danger">{t("unavailable")}</Alert>
        ) : items.length === 0 ? (
          <p className="text-text-muted">{t("watchEmpty")}</p>
        ) : (
          <ScrollRegion labelledBy="watch-title">
            <table className="w-full min-w-[36rem] text-left text-sm">
              <thead className="text-text-muted">
                <tr>
                  <th scope="col" className="py-2 pr-3 font-medium">
                    {t("symbol")}
                  </th>
                  <th scope="col" className="py-2 pr-3 text-right font-medium">
                    {t("price")}
                  </th>
                  <th scope="col" className="py-2 pr-3 text-right font-medium">
                    {t("change")}
                  </th>
                  <th scope="col" className="py-2 font-medium">
                    <span className="sr-only">{t("actions")}</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {items.map((i) => {
                  const dir = trend(i.quote?.change_pct);
                  return (
                    <tr key={i.symbol} className="border-border border-t">
                      <th scope="row" className="py-2 pr-3 font-mono font-semibold" translate="no">
                        {i.symbol}
                      </th>
                      <td className="py-2 pr-3 text-right tabular-nums">
                        {i.quote ? money(i.quote.price) : t("noPrice")}
                      </td>
                      <td className={`py-2 pr-3 text-right tabular-nums ${changeClass[dir]}`}>
                        {i.quote?.change_pct != null ? (
                          <>
                            <span aria-hidden="true">{arrow[dir]} </span>
                            {t("percent", { value: plain(i.quote.change_pct) })}
                          </>
                        ) : (
                          "—"
                        )}
                      </td>
                      <td className="py-2">
                        <span className="flex flex-wrap justify-end gap-3">
                          {main ? (
                            <ResearchButton
                              tenantId={tenantId}
                              workspaceId={main.id}
                              market={market}
                              marketName={marketName}
                              symbol={i.symbol}
                            />
                          ) : null}
                          <MarketButton
                            method="DELETE"
                            path={`${path}/watchlist/${encodeURIComponent(i.symbol)}`}
                            label={t("remove")}
                          />
                        </span>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </ScrollRegion>
        )}
        <WatchForm tenantId={tenantId} market={market} />
        <p className="text-text-muted text-sm">{t("priceNote")}</p>
      </section>

      <section aria-labelledby="alerts-title" className="flex flex-col gap-3">
        <h2 id="alerts-title" className="text-lg font-semibold">
          {t("alerts")}
        </h2>
        <p className="text-text-muted max-w-prose text-sm">{t("alertsIntro")}</p>
        <AlertForm tenantId={tenantId} market={market} symbols={symbols} />
        {alerts.ok && alerts.data.length > 0 ? (
          <ul className="flex flex-col gap-2">
            {alerts.data.map((a) => (
              <li key={a.id}>
                <Card className="flex flex-wrap items-center justify-between gap-2">
                  <span className="flex flex-col">
                    <span>
                      <span className="font-mono font-semibold" translate="no">
                        {a.symbol}
                      </span>{" "}
                      {t(a.direction === "above" ? "alertAbove" : "alertBelow", {
                        price: money(a.target),
                      })}
                    </span>
                    <span className="text-text-muted text-sm">
                      {a.status === "fired" && a.fired_at
                        ? t("alertFired", {
                            price: money(a.fired_price ?? a.target),
                            when: format.dateTime(new Date(a.fired_at), {
                              dateStyle: "medium",
                              timeStyle: "short",
                            }),
                          })
                        : t("alertActive", { name: a.created_by_name ?? "—" })}
                    </span>
                  </span>
                  <MarketButton
                    method="DELETE"
                    path={`${path}/alerts/${a.id}`}
                    label={t("remove")}
                  />
                </Card>
              </li>
            ))}
          </ul>
        ) : null}
      </section>

      <section aria-labelledby="practice-title" className="flex flex-col gap-3">
        <h2 id="practice-title" className="text-lg font-semibold">
          {t("practice")}
        </h2>
        <p className="text-text-muted max-w-prose text-sm">
          {t("practiceIntro", {
            cash: practice.ok ? money(practice.data.cash_start) : "",
          })}
        </p>
        {!practice.ok ? (
          <Alert tone="danger">{t("unavailable")}</Alert>
        ) : (
          <>
            <div className="grid gap-4 sm:grid-cols-3">
              <Card>
                <p className="text-text-muted text-sm">{t("cash")}</p>
                <p className="text-2xl font-semibold tabular-nums">{money(practice.data.cash)}</p>
              </Card>
              <Card>
                <p className="text-text-muted text-sm">{t("shares")}</p>
                <p className="text-2xl font-semibold tabular-nums">{money(invested)}</p>
              </Card>
              <Card>
                <p className="text-text-muted text-sm">{t("total")}</p>
                <p className="text-2xl font-semibold tabular-nums">
                  {money(Number(practice.data.cash) + invested)}
                </p>
                <p className="text-text-muted text-sm">
                  {t("started", { cash: money(practice.data.cash_start) })}
                </p>
              </Card>
            </div>
            <TradeForm tenantId={tenantId} market={market} symbols={symbols} />
            {holdings.length > 0 ? (
              <ScrollRegion labelledBy="holdings-title">
                <table className="w-full min-w-[32rem] text-left text-sm">
                  <caption id="holdings-title" className="py-2 text-left font-medium">
                    {t("holdings")}
                  </caption>
                  <thead className="text-text-muted">
                    <tr>
                      <th scope="col" className="py-2 pr-3 font-medium">
                        {t("symbol")}
                      </th>
                      <th scope="col" className="py-2 pr-3 text-right font-medium">
                        {t("quantity")}
                      </th>
                      <th scope="col" className="py-2 pr-3 text-right font-medium">
                        {t("averagePrice")}
                      </th>
                      <th scope="col" className="py-2 text-right font-medium">
                        {t("value")}
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {holdings.map((h) => {
                      const value = holdingValue(h.quantity, priceOf(h.symbol));
                      return (
                        <tr key={h.symbol} className="border-border border-t">
                          <th
                            scope="row"
                            className="py-2 pr-3 font-mono font-semibold"
                            translate="no"
                          >
                            {h.symbol}
                          </th>
                          <td className="py-2 pr-3 text-right tabular-nums">
                            {format.number(h.quantity)}
                          </td>
                          <td className="py-2 pr-3 text-right tabular-nums">
                            {money(h.average_price)}
                          </td>
                          <td className="py-2 text-right tabular-nums">
                            {value == null ? t("watchToValue") : money(value)}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </ScrollRegion>
            ) : null}
            {practice.data.trades.length > 0 ? (
              <details>
                <summary className="text-primary w-fit cursor-pointer text-sm font-medium">
                  {t("trades", { count: practice.data.trades.length })}
                </summary>
                <ul className="mt-2 flex flex-col gap-1 text-sm">
                  {practice.data.trades.map((tr) => (
                    <li key={tr.id}>
                      {t(tr.side === "buy" ? "tradeBuy" : "tradeSell", {
                        quantity: format.number(tr.quantity),
                        symbol: tr.symbol,
                        price: money(tr.price),
                      })}{" "}
                      <span className="text-text-muted">
                        {format.dateTime(new Date(tr.created_at), {
                          dateStyle: "medium",
                          timeStyle: "short",
                        })}
                        {tr.user_name ? ` · ${tr.user_name}` : ""}
                      </span>
                    </li>
                  ))}
                </ul>
              </details>
            ) : null}
            <div>
              <MarketButton
                method="POST"
                path={`${path}/practice/reset`}
                label={t("reset")}
                confirm={t("resetConfirm")}
              />
            </div>
          </>
        )}
      </section>
    </div>
  );
}
