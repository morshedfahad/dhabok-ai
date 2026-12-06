import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { apiGet } from "@/lib/server-api";
import type { PaymentOrder } from "@/lib/types";

export const dynamic = "force-dynamic";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("credits.result");
  return { title: t("title") };
}

/**
 * Where the payment providers send the customer back. Reading the order
 * also asks the provider whether it has been paid.
 */
export default async function PaymentResultPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<{ order?: string | string[] }>;
}) {
  const { tenantId } = await params;
  const { order: rawOrder } = await searchParams;
  const order = typeof rawOrder === "string" && UUID.test(rawOrder) ? rawOrder : null;
  const t = await getTranslations("credits.result");
  const format = await getFormatter();
  const res = order
    ? await apiGet<PaymentOrder>(`/tenants/${tenantId}/payment-orders/${order}`)
    : null;
  const back = `/orgs/${tenantId}/credits`;
  const here = `${back}/return?order=${order ?? ""}`;
  const link = "text-primary underline-offset-4 hover:underline";

  let body;
  if (!res || !res.ok) {
    body = <Alert tone="danger">{t("notFound")}</Alert>;
  } else {
    const o = res.data;
    const what = {
      credits: format.number(Number(o.credits)),
      price: format.number(Number(o.amount), { style: "currency", currency: o.currency }),
    };
    body =
      o.status === "paid" ? (
        <Alert tone="success">{t("paid", what)}</Alert>
      ) : o.status === "pending" ? (
        <Alert tone="info">
          {t("pending")}{" "}
          <Link href={here} className={link}>
            {t("check")}
          </Link>
        </Alert>
      ) : o.status === "cancelled" ? (
        <Alert tone="info">{t("cancelled")}</Alert>
      ) : (
        <Alert tone="danger">{t("failed")}</Alert>
      );
  }

  return (
    <div className="flex max-w-prose flex-col gap-4">
      <h1 className="text-xl font-semibold">{t("title")}</h1>
      <Card>
        <div className="flex flex-col gap-4">
          {body}
          <Link href={back} className={link}>
            {t("back")}
          </Link>
        </div>
      </Card>
    </div>
  );
}
