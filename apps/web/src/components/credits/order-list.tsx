import { getFormatter, getTranslations } from "next-intl/server";

import { ScrollRegion } from "@dhabok/ui/scroll-region";
import type { PaymentOrder } from "@/lib/types";

const STATUSES = ["pending", "paid", "failed", "cancelled"] as const;

export function statusKey(status: string): (typeof STATUSES)[number] | "other" {
  return STATUSES.find((s) => s === status) ?? "other";
}

const TONE: Record<string, string> = {
  paid: "text-success",
  failed: "text-danger",
};

/** Credit purchases, newest first. */
export async function OrderList({ orders }: { orders: PaymentOrder[] }) {
  const t = await getTranslations("credits.orders");
  const tb = await getTranslations("credits.buy");
  const format = await getFormatter();
  return (
    <ScrollRegion labelledBy="orders-title">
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
              {t("price")}
            </th>
            <th scope="col" className="px-4 py-3 font-medium">
              {t("status")}
            </th>
          </tr>
        </thead>
        <tbody>
          {orders.map((o) => (
            <tr key={o.id} className="border-border border-t align-top text-sm">
              <td className="px-4 py-3 whitespace-nowrap">
                {format.dateTime(new Date(o.created_at), {
                  dateStyle: "medium",
                  timeStyle: "short",
                })}
              </td>
              <td className="px-4 py-3">
                {tb("credits", { credits: format.number(Number(o.credits)) })}
                <span className="text-text-muted">
                  {" · "}
                  {o.provider === "stripe" ? tb("stripe") : tb("sslcommerz")}
                  {o.sandbox ? ` · ${tb("testMode")}` : ""}
                </span>
              </td>
              <td className="px-4 py-3 text-end whitespace-nowrap">
                {format.number(Number(o.amount), { style: "currency", currency: o.currency })}
              </td>
              <td className={`px-4 py-3 whitespace-nowrap ${TONE[o.status] ?? ""}`}>
                {t(`state.${statusKey(o.status)}`)}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </ScrollRegion>
  );
}
