import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import { AlertRuleForm } from "@/components/monitoring/alert-rules";
import { DailyChart } from "@/components/monitoring/daily-chart";
import { RunStatus } from "@/components/monitoring/run-status";
import { apiGet } from "@/lib/server-api";
import type { AlertsView, MonitoringSummary, RunList } from "@/lib/types";

export const dynamic = "force-dynamic";

const PAGE = 50;
const PERIODS = [7, 30, 90] as const;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("monitoring");
  return { title: t("title") };
}

function one(v: string | string[] | undefined): string {
  return Array.isArray(v) ? (v[0] ?? "") : (v ?? "");
}

export default async function MonitoringPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const { tenantId } = await params;
  const query = await searchParams;
  const days = PERIODS.find((p) => String(p) === one(query.days)) ?? 7;
  const failed = one(query.failed) === "1";
  const page = Math.max(1, Math.min(10_000, Number.parseInt(one(query.page) || "1", 10) || 1));
  const t = await getTranslations("monitoring");
  const format = await getFormatter();
  const [summary, runs, alerts] = await Promise.all([
    apiGet<MonitoringSummary>(`/tenants/${tenantId}/monitoring/summary?days=${days}`),
    apiGet<RunList>(
      `/tenants/${tenantId}/monitoring/runs?days=${days}&limit=${PAGE}&offset=${(page - 1) * PAGE}${
        failed ? "&failed=true" : ""
      }`,
    ),
    apiGet<AlertsView>(`/tenants/${tenantId}/monitoring/alerts`),
  ]);
  const base = `/orgs/${tenantId}/monitoring`;
  const href = (o: { days?: number; failed?: boolean; page?: number }) => {
    const q = new URLSearchParams();
    const d = o.days ?? days;
    const f = o.failed ?? failed;
    if (d !== 7) q.set("days", String(d));
    if (f) q.set("failed", "1");
    if (o.page && o.page > 1) q.set("page", String(o.page));
    const s = q.toString();
    return s ? `${base}?${s}` : base;
  };
  const credits = (v: string) => format.number(Number(v), { maximumFractionDigits: 4 });
  const count = (v: number) => format.number(v);
  const link = "text-primary underline-offset-4 hover:underline";

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <h1 className="text-xl font-semibold">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
      </div>
      {!summary.ok ? (
        <Alert tone={summary.error.status === 403 ? "info" : "danger"}>
          {summary.error.status === 403
            ? t("forbidden")
            : summary.error.code === "module_not_enabled"
              ? t("notEnabled")
              : t("unavailable")}
        </Alert>
      ) : (
        <>
          <nav aria-label={t("period")} className="flex flex-wrap gap-2">
            {PERIODS.map((p) => (
              <Link
                key={p}
                href={href({ days: p, page: 1 })}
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

          <section aria-labelledby="totals-title" className="flex flex-col gap-3">
            <h2 id="totals-title" className="sr-only">
              {t("totals")}
            </h2>
            <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
              <Card>
                <p className="text-text-muted text-sm">{t("runs")}</p>
                <p className="text-2xl font-semibold" data-testid="monitoring-runs">
                  {count(summary.data.totals.runs)}
                </p>
                <p className="text-text-muted text-sm">
                  {t("runsSplit", {
                    chat: summary.data.totals.chat_replies,
                    workflows: summary.data.totals.workflow_runs,
                  })}
                </p>
              </Card>
              <Card>
                <p className="text-text-muted text-sm">{t("failed")}</p>
                <p
                  className={`text-2xl font-semibold ${
                    summary.data.totals.failed_runs > 0 ? "text-danger" : ""
                  }`}
                >
                  {count(summary.data.totals.failed_runs)}
                </p>
                <p className="text-text-muted text-sm">
                  {t("toolErrors", {
                    errors: summary.data.totals.tool_errors,
                    calls: summary.data.totals.tool_calls,
                  })}
                </p>
              </Card>
              <Card>
                <p className="text-text-muted text-sm">{t("creditsUsed")}</p>
                <p className="text-2xl font-semibold">
                  {credits(summary.data.totals.credits_used)}
                </p>
                <p className="text-text-muted text-sm">
                  {t("balance", { balance: credits(summary.data.balance) })}
                </p>
              </Card>
              <Card>
                <p className="text-text-muted text-sm">{t("tokens")}</p>
                <p className="text-2xl font-semibold">
                  {count(summary.data.totals.input_tokens + summary.data.totals.output_tokens)}
                </p>
                <p className="text-text-muted text-sm">
                  {t("tokensSplit", {
                    input: summary.data.totals.input_tokens,
                    output: summary.data.totals.output_tokens,
                  })}
                </p>
              </Card>
            </div>
          </section>

          <section aria-labelledby="daily-title" className="flex flex-col gap-3">
            <h2 id="daily-title" className="text-lg font-semibold">
              {t("daily")}
            </h2>
            <Card>
              <DailyChart days={summary.data.daily} />
            </Card>
          </section>

          <section aria-labelledby="agents-title" className="flex flex-col gap-3">
            <h2 id="agents-title" className="text-lg font-semibold">
              {t("byAgent")}
            </h2>
            {summary.data.agents.length === 0 ? (
              <p className="text-text-muted">{t("noAgents")}</p>
            ) : (
              <ScrollRegion labelledBy="agents-title">
                <table className="w-full min-w-[36rem] text-left">
                  <thead className="bg-surface-muted text-text-muted text-sm">
                    <tr>
                      <th scope="col" className="px-4 py-3 font-medium">
                        {t("agent")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("calls")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("failed")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("tokens")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("creditsUsed")}
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {summary.data.agents.map((a) => (
                      <tr key={a.agent_id ?? "none"} className="border-border border-t text-sm">
                        <td className="px-4 py-3 break-words">{a.name ?? t("deleted")}</td>
                        <td className="px-4 py-3 text-end">{count(a.calls)}</td>
                        <td className="px-4 py-3 text-end">{count(a.failed_calls)}</td>
                        <td className="px-4 py-3 text-end">
                          {count(a.input_tokens + a.output_tokens)}
                        </td>
                        <td className="px-4 py-3 text-end">{credits(a.credits_used)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </ScrollRegion>
            )}
          </section>

          <section aria-labelledby="runs-title" className="flex flex-col gap-3">
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <h2 id="runs-title" className="text-lg font-semibold">
                {t("runsTitle")}
              </h2>
              <Link href={href({ failed: !failed, page: 1 })} className={`${link} text-sm`}>
                {failed ? t("showAll") : t("showFailed")}
              </Link>
            </div>
            {!runs.ok ? (
              <Alert tone="danger">{t("unavailable")}</Alert>
            ) : runs.data.items.length === 0 ? (
              <p className="text-text-muted">{failed ? t("noFailed") : t("noRuns")}</p>
            ) : (
              <ScrollRegion labelledBy="runs-title">
                <table className="w-full min-w-[48rem] text-left">
                  <thead className="bg-surface-muted text-text-muted text-sm">
                    <tr>
                      <th scope="col" className="px-4 py-3 font-medium">
                        {t("when")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-medium">
                        {t("what")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-medium">
                        {t("statusColumn")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("tokens")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("creditsUsed")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("duration")}
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {runs.data.items.map((r) => (
                      <tr key={`${r.kind}-${r.id}`} className="border-border border-t text-sm">
                        <td className="px-4 py-3 whitespace-nowrap">
                          <Link href={`${base}/runs/${r.kind}/${r.id}`} className={link}>
                            {format.dateTime(new Date(r.created_at), {
                              dateStyle: "medium",
                              timeStyle: "short",
                            })}
                          </Link>
                        </td>
                        <td className="px-4 py-3 break-words">
                          <span className="text-text-muted">{t(`kind.${r.kind}`)} · </span>
                          {r.subject_name ?? t("deleted")}
                          {r.tool_calls > 0 ? (
                            <span className="text-text-muted">
                              {" "}
                              · {t("toolCount", { count: r.tool_calls })}
                            </span>
                          ) : null}
                        </td>
                        <td className="px-4 py-3">
                          <RunStatus status={r.status} errorCode={r.error_code} />
                        </td>
                        <td className="px-4 py-3 text-end">
                          {count(r.input_tokens + r.output_tokens)}
                        </td>
                        <td className="px-4 py-3 text-end">{credits(r.credits_used)}</td>
                        <td className="px-4 py-3 text-end whitespace-nowrap">
                          {r.duration_ms === null
                            ? "—"
                            : t("seconds", {
                                seconds: format.number(r.duration_ms / 1000, {
                                  maximumFractionDigits: 1,
                                }),
                              })}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </ScrollRegion>
            )}
            {runs.ok && (page > 1 || runs.data.has_more) ? (
              <nav aria-label={t("pages")} className="flex gap-4 text-sm">
                {page > 1 ? (
                  <Link href={href({ page: page - 1 })} className={link}>
                    {t("newer")}
                  </Link>
                ) : null}
                {runs.data.has_more ? (
                  <Link href={href({ page: page + 1 })} className={link}>
                    {t("older")}
                  </Link>
                ) : null}
              </nav>
            ) : null}
          </section>

          {alerts.ok ? (
            <section aria-labelledby="alerts-title" className="flex flex-col gap-3">
              <h2 id="alerts-title" className="text-lg font-semibold">
                {t("alerts.title")}
              </h2>
              <p className="text-text-muted max-w-prose">
                {alerts.data.can_manage ? t("alerts.intro") : t("alerts.ownersOnly")}
              </p>
              <div className="grid gap-4 lg:grid-cols-3">
                {alerts.data.rules.map((rule) => (
                  <Card key={rule.kind}>
                    <AlertRuleForm
                      tenantId={tenantId}
                      rule={rule}
                      canManage={alerts.data.can_manage}
                    />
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
                      {t(`alerts.fired.${e.kind}`, {
                        value: credits(e.value),
                        threshold: credits(e.threshold),
                      })}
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
          ) : null}
        </>
      )}
    </div>
  );
}
