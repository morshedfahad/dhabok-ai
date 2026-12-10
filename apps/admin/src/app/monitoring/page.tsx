import { GrowthFunnel as GrowthFunnelCard } from "@/components/monitoring/growth-funnel";
import { Card, PageHeader } from "@dhabok/ui/card";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { PlatformAlertForm } from "@/components/monitoring/alert-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { PlatformAlerts, PlatformSummary, GrowthFunnel } from "@/lib/types";

export const dynamic = "force-dynamic";

const PERIODS = [7, 30, 90] as const;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("monitoring");
  return { title: t("title") };
}

function rate(errors: number, calls: number): number {
  return calls > 0 ? errors / calls : 0;
}

export default async function MonitoringPage({
  searchParams,
}: {
  searchParams: Promise<{ days?: string | string[] }>;
}) {
  const staff = await requireStaff("/monitoring");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("monitoring");
  if (!can(staff, P.monitoringRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const { days: rawDays } = await searchParams;
  const days = PERIODS.find((p) => String(p) === String(rawDays ?? "")) ?? 7;
  const [summary, alerts, growth] = await Promise.all([
    apiGet<PlatformSummary>(`/admin/monitoring/summary?days=${days}`),
    apiGet<PlatformAlerts>("/admin/monitoring/alerts"),
    apiGet<GrowthFunnel>(`/admin/monitoring/growth?days=${days}`),
  ]);
  if (!summary.ok || !alerts.ok) return <LoadFailed />;
  const format = await getFormatter();
  const s = summary.data;
  const n = (v: number) => format.number(v);
  const dec = (v: string) => format.number(Number(v), { maximumFractionDigits: 4 });
  const usd = (v: string) =>
    format.number(Number(v), { style: "currency", currency: "USD", maximumFractionDigits: 4 });
  const pct = (v: number) => format.number(v, { style: "percent", maximumFractionDigits: 1 });
  const most = Math.max(1, ...s.daily.map((d) => d.runs));
  const th = "px-4 py-3 font-medium";
  const thEnd = "px-4 py-3 text-end font-medium";
  const td = "px-4 py-3";
  const tdEnd = "px-4 py-3 text-end whitespace-nowrap";
  const day = (v: string) =>
    format.dateTime(new Date(`${v}T00:00:00Z`), {
      month: "short",
      day: "numeric",
      timeZone: "UTC",
    });

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <nav aria-label={t("period")} className="flex flex-wrap gap-2">
        {PERIODS.map((p) => (
          <Link
            key={p}
            href={p === 7 ? "/monitoring" : `/monitoring?days=${p}`}
            aria-current={p === days ? "page" : undefined}
            className={`rounded-ui border px-3 py-1.5 text-sm ${
              p === days
                ? "border-primary bg-primary text-primary-fg"
                : "border-border hover:bg-surface-muted"
            }`}
          >
            {t("lastDays", { days: p })}
          </Link>
        ))}
      </nav>
      {growth.ok ? <GrowthFunnelCard funnel={growth.data} /> : null}

      <section aria-labelledby="totals-title" className="flex flex-col gap-3">
        <h2 id="totals-title" className="sr-only">
          {t("totals")}
        </h2>
        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
          <Card>
            <p className="text-text-muted text-sm">{t("runs")}</p>
            <p className="text-2xl font-semibold" data-testid="platform-runs">
              {n(s.totals.runs)}
            </p>
            <p className="text-text-muted text-sm">
              {t("failedOf", { failed: s.totals.failed_runs })} ·{" "}
              {t("organizationsActive", { count: s.totals.active_organizations })}
            </p>
          </Card>
          <Card>
            <p className="text-text-muted text-sm">{t("modelErrors")}</p>
            <p
              className={`text-2xl font-semibold ${s.totals.model_errors > 0 ? "text-danger" : ""}`}
            >
              {pct(rate(s.totals.model_errors, s.totals.model_calls))}
            </p>
            <p className="text-text-muted text-sm">
              {t("errorsOfCalls", { errors: s.totals.model_errors, calls: s.totals.model_calls })}
              {" · "}
              {t("toolErrors", { errors: s.totals.tool_errors, calls: s.totals.tool_calls })}
            </p>
          </Card>
          <Card>
            <p className="text-text-muted text-sm">{t("cost")}</p>
            <p className="text-2xl font-semibold">{usd(s.totals.cost_usd)}</p>
            <p className="text-text-muted text-sm">
              {t("tokens", { count: s.totals.input_tokens + s.totals.output_tokens })}
            </p>
          </Card>
          <Card>
            <p className="text-text-muted text-sm">{t("credits")}</p>
            <p className="text-2xl font-semibold">{dec(s.totals.credits_used)}</p>
            <p className="text-text-muted text-sm">
              {t("creditsSold", { credits: dec(s.totals.credits_sold) })}
            </p>
          </Card>
        </div>
        <Card>
          <h3 className="font-semibold">{t("revenue")}</h3>
          {s.revenue.length === 0 ? (
            <p className="text-text-muted text-sm">{t("noRevenue")}</p>
          ) : (
            <ul className="flex flex-wrap gap-x-6 gap-y-1 text-sm">
              {s.revenue.map((r) => (
                <li key={r.currency}>
                  <span className="font-semibold">
                    {format.number(Number(r.amount), { style: "currency", currency: r.currency })}
                  </span>{" "}
                  <span className="text-text-muted">{t("orders", { count: r.orders })}</span>
                </li>
              ))}
            </ul>
          )}
          <p className="text-text-muted mt-2 text-sm">{t("revenueNote")}</p>
        </Card>
      </section>

      <section aria-labelledby="daily-title" className="flex flex-col gap-3">
        <h2 id="daily-title" className="text-lg font-semibold">
          {t("daily")}
        </h2>
        <Card className="flex flex-col gap-3">
          <div aria-hidden="true" className="flex h-40 items-end gap-1">
            {s.daily.map((d) => (
              <div
                key={d.day}
                title={`${day(d.day)}: ${t("chartTip", { runs: d.runs, failed: d.failed_runs, cost: usd(d.cost_usd) })}`}
                className="bg-surface-muted flex h-full min-w-1 flex-1 flex-col justify-end overflow-hidden rounded-sm"
              >
                <div
                  className="bg-primary flex flex-col justify-end"
                  style={{ height: `${(d.runs / most) * 100}%` }}
                >
                  <div
                    className="bg-danger"
                    style={{ height: d.runs ? `${(d.failed_runs / d.runs) * 100}%` : 0 }}
                  />
                </div>
              </div>
            ))}
          </div>
          <div aria-hidden="true" className="text-text-muted flex justify-between text-xs">
            <span>{s.daily[0] ? day(s.daily[0].day) : ""}</span>
            <span>{s.daily.at(-1) ? day(s.daily.at(-1)?.day ?? "") : ""}</span>
          </div>
          <table className="sr-only">
            <caption>{t("daily")}</caption>
            <thead>
              <tr>
                <th scope="col">{t("day")}</th>
                <th scope="col">{t("runs")}</th>
                <th scope="col">{t("failed")}</th>
                <th scope="col">{t("cost")}</th>
              </tr>
            </thead>
            <tbody>
              {s.daily.map((d) => (
                <tr key={d.day}>
                  <th scope="row">{day(d.day)}</th>
                  <td>{d.runs}</td>
                  <td>{d.failed_runs}</td>
                  <td>{usd(d.cost_usd)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </Card>
      </section>

      <section aria-labelledby="models-title" className="flex flex-col gap-3">
        <h2 id="models-title" className="text-lg font-semibold">
          {t("models")}
        </h2>
        {s.models.length === 0 ? (
          <p className="text-text-muted">{t("noCalls")}</p>
        ) : (
          <ScrollRegion labelledBy="models-title">
            <table className="w-full min-w-[44rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className={th}>
                    {t("model")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("calls")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("errorRate")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("avgTime")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("cost")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {s.models.map((m) => (
                  <tr key={m.model_id} className="border-border border-t text-sm">
                    <td className={`${td} break-words`}>
                      {m.model_name} <span className="text-text-muted">· {m.provider_name}</span>
                    </td>
                    <td className={tdEnd}>{n(m.calls)}</td>
                    <td className={`${tdEnd} ${m.errors > 0 ? "text-danger" : ""}`}>
                      {pct(rate(m.errors, m.calls))}
                    </td>
                    <td className={tdEnd}>{t("ms", { ms: m.avg_latency_ms })}</td>
                    <td className={tdEnd}>{usd(m.cost_usd)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </ScrollRegion>
        )}
      </section>

      <section aria-labelledby="tools-title" className="flex flex-col gap-3">
        <h2 id="tools-title" className="text-lg font-semibold">
          {t("tools")}
        </h2>
        {s.tools.length === 0 ? (
          <p className="text-text-muted">{t("noToolCalls")}</p>
        ) : (
          <ScrollRegion labelledBy="tools-title">
            <table className="w-full min-w-[40rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className={th}>
                    {t("tool")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("calls")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("errorRate")}
                  </th>
                  <th scope="col" className={th}>
                    {t("topError")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("avgTime")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {s.tools.map((c) => (
                  <tr key={c.tool_key} className="border-border border-t text-sm">
                    <td className={`${td} font-mono break-all`} dir="ltr">
                      {c.tool_key}
                    </td>
                    <td className={tdEnd}>{n(c.calls)}</td>
                    <td className={`${tdEnd} ${c.errors > 0 ? "text-danger" : ""}`}>
                      {pct(rate(c.errors, c.calls))}
                    </td>
                    <td className={`${td} font-mono break-all`} dir="ltr">
                      {c.top_error ?? "—"}
                    </td>
                    <td className={tdEnd}>{t("ms", { ms: c.avg_latency_ms })}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </ScrollRegion>
        )}
      </section>

      <section aria-labelledby="orgs-title" className="flex flex-col gap-3">
        <h2 id="orgs-title" className="text-lg font-semibold">
          {t("organizations")}
        </h2>
        {s.organizations.length === 0 ? (
          <p className="text-text-muted">{t("noCalls")}</p>
        ) : (
          <ScrollRegion labelledBy="orgs-title">
            <table className="w-full min-w-[40rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className={th}>
                    {t("organization")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("calls")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("errorRate")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("credits")}
                  </th>
                  <th scope="col" className={thEnd}>
                    {t("cost")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {s.organizations.map((o) => (
                  <tr key={o.tenant_id} className="border-border border-t text-sm">
                    <td className={`${td} break-words`}>
                      {can(staff, P.tenantsRead) ? (
                        <Link
                          href={`/organizations/${o.tenant_id}`}
                          className="text-primary underline-offset-4 hover:underline"
                        >
                          {o.name}
                        </Link>
                      ) : (
                        o.name
                      )}
                    </td>
                    <td className={tdEnd}>{n(o.model_calls)}</td>
                    <td className={`${tdEnd} ${o.model_errors > 0 ? "text-danger" : ""}`}>
                      {pct(rate(o.model_errors, o.model_calls))}
                    </td>
                    <td className={tdEnd}>{dec(o.credits_used)}</td>
                    <td className={tdEnd}>{usd(o.cost_usd)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </ScrollRegion>
        )}
      </section>

      <section aria-labelledby="alerts-title" className="flex flex-col gap-3">
        <h2 id="alerts-title" className="text-lg font-semibold">
          {t("alerts.title")}
        </h2>
        <p className="text-text-muted max-w-prose">
          {alerts.data.can_manage ? t("alerts.intro") : t("alerts.readOnly")}
        </p>
        <div className="grid gap-4 lg:grid-cols-3">
          {alerts.data.rules.map((rule) => (
            <Card key={rule.kind}>
              <PlatformAlertForm rule={rule} canManage={alerts.data.can_manage} />
            </Card>
          ))}
        </div>
        <h3 id="alert-history-title" className="font-semibold">
          {t("alerts.history")}
        </h3>
        {alerts.data.events.length === 0 ? (
          <p className="text-text-muted">{t("alerts.none")}</p>
        ) : (
          <ul className="flex flex-col gap-2" aria-labelledby="alert-history-title">
            {alerts.data.events.map((e) => (
              <li key={e.id} className="border-border rounded-ui border px-4 py-3 text-sm">
                <span className="font-medium">{t(`alerts.kind.${e.kind}`)}</span>
                {" · "}
                {t(`alerts.fired.${e.kind}`, { value: dec(e.value), threshold: dec(e.threshold) })}
                <span className="text-text-muted">
                  {" · "}
                  {format.dateTime(new Date(e.created_at), {
                    dateStyle: "medium",
                    timeStyle: "short",
                  })}
                  {" · "}
                  {t("alerts.emailed", { count: e.recipients })}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
