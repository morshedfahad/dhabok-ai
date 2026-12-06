import { Card, PageHeader } from "@dhabok/ui/card";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import type { Metadata } from "next";
import { getFormatter, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { CreditPackForm } from "@/components/payments/credit-pack-form";
import { PaymentProviderForm } from "@/components/payments/payment-provider-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { CreditPack, PaymentOrderPage, PaymentProviderView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("payments");
  return { title: t("title") };
}

const STATUSES = ["pending", "paid", "failed", "cancelled"] as const;
const status = (s: string) => STATUSES.find((x) => x === s) ?? "other";

export default async function PaymentsPage() {
  const staff = await requireStaff("/payments");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("payments");
  const format = await getFormatter();
  if (!can(staff, P.billingRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const [providers, packs, orders] = await Promise.all([
    apiGet<PaymentProviderView[]>("/admin/billing/payment-providers"),
    apiGet<CreditPack[]>("/admin/billing/credit-packs"),
    apiGet<PaymentOrderPage>("/admin/billing/payment-orders?limit=50"),
  ]);
  if (!providers.ok || !packs.ok || !orders.ok) return <LoadFailed />;
  const canManage = can(staff, P.billingManage);
  const money = (amount: string, currency: string) =>
    format.number(Number(amount), { style: "currency", currency });

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />

      <section aria-labelledby="providers-title" className="flex flex-col gap-4">
        <h2 id="providers-title" className="text-lg font-semibold">
          {t("providers")}
        </h2>
        <div className="grid gap-4 xl:grid-cols-2">
          {providers.data.map((p) => (
            <Card key={p.kind} className="flex flex-col gap-4">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="font-semibold">
                  {t(`provider.${p.kind === "stripe" ? "stripe" : "sslcommerz"}`)}
                </h3>
                <span className="bg-surface-muted text-text-muted rounded px-2 py-0.5 text-xs">
                  {p.enabled ? (p.sandbox ? t("onSandbox") : t("onLive")) : t("off")}
                </span>
              </div>
              <p className="text-text-muted text-sm">
                {p.kind === "stripe" ? t("stripeIntro") : t("sslcommerzIntro")}
              </p>
              <PaymentProviderForm provider={p} canManage={canManage} />
            </Card>
          ))}
        </div>
      </section>

      <section aria-labelledby="packs-title" className="flex flex-col gap-4">
        <h2 id="packs-title" className="text-lg font-semibold">
          {t("packs")}
        </h2>
        <p className="text-text-muted max-w-prose text-sm">{t("packsIntro")}</p>
        <Card className="flex flex-col gap-6">
          {packs.data.length === 0 ? <p className="text-text-muted">{t("noPacks")}</p> : null}
          {canManage
            ? packs.data.map((pack) => <CreditPackForm key={pack.id} pack={pack} />)
            : packs.data.map((pack) => (
                <p key={pack.id}>
                  {t("packLine", {
                    credits: format.number(Number(pack.credits)),
                    price: money(pack.price, pack.currency),
                  })}
                  {pack.active ? "" : ` · ${t("packHidden")}`}
                </p>
              ))}
          {canManage ? (
            <div className="border-border flex flex-col gap-2 border-t pt-4">
              <h3 className="font-medium">{t("newPack")}</h3>
              <CreditPackForm />
            </div>
          ) : null}
        </Card>
      </section>

      <section aria-labelledby="orders-title" className="flex flex-col gap-4">
        <h2 id="orders-title" className="text-lg font-semibold">
          {t("orders", { total: orders.data.total })}
        </h2>
        {orders.data.items.length === 0 ? (
          <p className="text-text-muted">{t("noOrders")}</p>
        ) : (
          <ScrollRegion labelledBy="orders-title">
            <table className="w-full min-w-[48rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("when")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("organization")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("what")}
                  </th>
                  <th scope="col" className="px-4 py-3 text-end font-medium">
                    {t("price")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("status")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {orders.data.items.map((o) => (
                  <tr key={o.id} className="border-border border-t align-top text-sm">
                    <td className="px-4 py-3 whitespace-nowrap">
                      {format.dateTime(new Date(o.created_at), {
                        dateStyle: "medium",
                        timeStyle: "short",
                      })}
                    </td>
                    <td className="px-4 py-3 break-words">
                      {o.tenant_name}
                      {o.by_email ? <span className="text-text-muted"> · {o.by_email}</span> : null}
                    </td>
                    <td className="px-4 py-3">
                      {t("packLine", {
                        credits: format.number(Number(o.credits)),
                        price: t(`provider.${o.provider === "stripe" ? "stripe" : "sslcommerz"}`),
                      })}
                      {o.sandbox ? <span className="text-text-muted"> · {t("test")}</span> : null}
                    </td>
                    <td className="px-4 py-3 text-end whitespace-nowrap">
                      {money(o.amount, o.currency)}
                    </td>
                    <td className="px-4 py-3 whitespace-nowrap">
                      {t(`state.${status(o.status)}`)}
                      {o.failure ? <span className="text-text-muted"> · {o.failure}</span> : null}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </ScrollRegion>
        )}
      </section>
    </div>
  );
}
