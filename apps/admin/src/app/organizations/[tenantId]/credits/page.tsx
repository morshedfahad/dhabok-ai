import { Card, PageHeader } from "@dhabok/ui/card";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { AdjustForm } from "@/components/credits/adjust-form";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { TenantCredits } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("credits");
  return { title: t("orgTitle") };
}

const KINDS = ["starting", "grant", "adjustment", "usage"] as const;
const kindKey = (k: string) => KINDS.find((x) => x === k) ?? "other";

export default async function OrganizationCreditsPage({
  params,
}: {
  params: Promise<{ tenantId: string }>;
}) {
  const { tenantId } = await params;
  const staff = await requireStaff(`/organizations/${tenantId}/credits`);
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("credits");
  if (!can(staff, P.billingRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("orgTitle")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<TenantCredits>(
    `/admin/tenants/${encodeURIComponent(tenantId)}/credits?limit=100`,
  );
  if (!res.ok) return <LoadFailed />;
  const format = await getFormatter();
  const n = (v: string) => format.number(Number(v), { maximumFractionDigits: 4 });
  const v = res.data;

  return (
    <div className="flex flex-col gap-6">
      <Link
        href="/organizations"
        className="text-primary text-sm underline-offset-4 hover:underline"
      >
        {t("back")}
      </Link>
      <PageHeader title={t("orgHeading", { name: v.tenant_name })} intro={t("orgIntro")} />
      <div className="grid gap-4 sm:grid-cols-2">
        <Card>
          <p className="text-text-muted text-sm">{t("balance")}</p>
          <p className="text-2xl font-semibold" data-testid="credit-balance">
            {n(v.balance)}
          </p>
        </Card>
        <Card>
          <p className="text-text-muted text-sm">{t("used30")}</p>
          <p className="text-2xl font-semibold">{n(v.used_last_30_days)}</p>
        </Card>
      </div>
      {can(staff, P.billingManage) ? (
        <Card className="flex max-w-2xl flex-col gap-4">
          <h2 className="text-lg font-semibold">{t("adjust")}</h2>
          <AdjustForm tenantId={tenantId} />
        </Card>
      ) : null}
      <section className="flex flex-col gap-3">
        <h2 id="history-title" className="text-lg font-semibold">
          {t("history")}
        </h2>
        {v.entries.length === 0 ? (
          <p className="text-text-muted">{t("noEntries")}</p>
        ) : (
          <ScrollRegion labelledBy="history-title">
            <table className="w-full min-w-[40rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("when")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("what")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("by")}
                  </th>
                  <th scope="col" className="px-4 py-3 text-end font-medium">
                    {t("amountColumn")}
                  </th>
                  <th scope="col" className="px-4 py-3 text-end font-medium">
                    {t("after")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {v.entries.map((e) => (
                  <tr key={e.id} className="border-border border-t align-top text-sm">
                    <td className="px-4 py-3 whitespace-nowrap">
                      {format.dateTime(new Date(e.created_at), {
                        dateStyle: "medium",
                        timeStyle: "short",
                      })}
                    </td>
                    <td className="px-4 py-3 break-words">
                      {t(`kind.${kindKey(e.kind)}`)}
                      {e.reason ? <span className="text-text-muted"> · {e.reason}</span> : null}
                    </td>
                    <td className="text-text-muted px-4 py-3 break-all">{e.by_email ?? "—"}</td>
                    <td className="px-4 py-3 text-end whitespace-nowrap">
                      {Number(e.amount) > 0 ? "+" : ""}
                      {n(e.amount)}
                    </td>
                    <td className="px-4 py-3 text-end whitespace-nowrap">{n(e.balance_after)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </ScrollRegion>
        )}
        {v.total > v.entries.length ? (
          <p className="text-text-muted text-sm">
            {t("showingNewest", { shown: v.entries.length, total: v.total })}
          </p>
        ) : null}
      </section>
    </div>
  );
}
