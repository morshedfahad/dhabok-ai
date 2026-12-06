import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import { RunStatus } from "@/components/monitoring/run-status";
import { apiGet } from "@/lib/server-api";
import type { RunTrace } from "@/lib/types";

export const dynamic = "force-dynamic";

const ID = /^[0-9a-f-]{36}$/i;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("monitoring.trace");
  return { title: t("title") };
}

export default async function RunTracePage({
  params,
}: {
  params: Promise<{ tenantId: string; kind: string; runId: string }>;
}) {
  const { tenantId, kind, runId } = await params;
  if ((kind !== "chat" && kind !== "workflow") || !ID.test(runId)) notFound();
  const t = await getTranslations("monitoring");
  const format = await getFormatter();
  const res = await apiGet<RunTrace>(`/tenants/${tenantId}/monitoring/runs/${kind}/${runId}`);
  if (!res.ok && res.error.status === 404) notFound();
  const back = `/orgs/${tenantId}/monitoring`;
  const when = (v: string) =>
    format.dateTime(new Date(v), { dateStyle: "medium", timeStyle: "medium" });
  const ms = (v: number) =>
    t("seconds", { seconds: format.number(v / 1000, { maximumFractionDigits: 2 }) });

  return (
    <div className="flex flex-col gap-6">
      <Link href={back} className="text-primary text-sm underline-offset-4 hover:underline">
        {t("trace.back")}
      </Link>
      {!res.ok ? (
        <Alert tone={res.error.status === 403 ? "info" : "danger"}>
          {res.error.status === 403 ? t("forbidden") : t("unavailable")}
        </Alert>
      ) : (
        <>
          <div className="flex flex-col gap-1">
            <h1 className="text-xl font-semibold">
              {t(`kind.${res.data.run.kind}`)} · {res.data.run.subject_name ?? t("deleted")}
            </h1>
            <p className="text-text-muted text-sm">{when(res.data.run.created_at)}</p>
          </div>
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
            <Card>
              <p className="text-text-muted text-sm">{t("statusColumn")}</p>
              <RunStatus status={res.data.run.status} errorCode={res.data.run.error_code} />
            </Card>
            <Card>
              <p className="text-text-muted text-sm">{t("tokens")}</p>
              <p className="text-lg font-semibold">
                {format.number(res.data.run.input_tokens + res.data.run.output_tokens)}
              </p>
            </Card>
            <Card>
              <p className="text-text-muted text-sm">{t("creditsUsed")}</p>
              <p className="text-lg font-semibold">
                {format.number(Number(res.data.run.credits_used), { maximumFractionDigits: 4 })}
              </p>
            </Card>
            <Card>
              <p className="text-text-muted text-sm">{t("duration")}</p>
              <p className="text-lg font-semibold">
                {res.data.run.duration_ms === null ? "—" : ms(res.data.run.duration_ms)}
              </p>
            </Card>
          </div>
          <p className="text-text-muted max-w-prose text-sm">{t("trace.private")}</p>

          <section aria-labelledby="steps-title" className="flex flex-col gap-3">
            <h2 id="steps-title" className="text-lg font-semibold">
              {t("trace.steps")}
            </h2>
            {res.data.steps.length === 0 ? (
              <p className="text-text-muted">{t("trace.noSteps")}</p>
            ) : (
              <ol className="flex flex-col gap-3">
                {res.data.steps.map((s) => (
                  <li key={`${s.position}-${s.created_at}`}>
                    <Card>
                      <div className="flex flex-wrap items-start justify-between gap-3">
                        <div className="flex flex-col">
                          <span className="font-medium">
                            {t("trace.step", { n: s.position })} · {s.label || t("deleted")}
                          </span>
                          <span className="text-text-muted text-sm">
                            {s.model_name ?? t("trace.noModel")} · {when(s.created_at)}
                          </span>
                        </div>
                        <RunStatus status={s.status} errorCode={s.error_code} />
                      </div>
                      <p className="text-text-muted mt-2 text-sm">
                        {t("trace.stepNumbers", {
                          input: s.input_tokens,
                          output: s.output_tokens,
                          time: ms(s.latency_ms),
                        })}
                      </p>
                    </Card>
                  </li>
                ))}
              </ol>
            )}
          </section>

          <section aria-labelledby="tools-title" className="flex flex-col gap-3">
            <h2 id="tools-title" className="text-lg font-semibold">
              {t("trace.tools")}
            </h2>
            {res.data.tool_calls.length === 0 ? (
              <p className="text-text-muted">{t("trace.noTools")}</p>
            ) : (
              <ScrollRegion labelledBy="tools-title">
                <table className="w-full min-w-[36rem] text-left">
                  <thead className="bg-surface-muted text-text-muted text-sm">
                    <tr>
                      <th scope="col" className="px-4 py-3 font-medium">
                        {t("trace.tool")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-medium">
                        {t("statusColumn")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("trace.http")}
                      </th>
                      <th scope="col" className="px-4 py-3 text-end font-medium">
                        {t("duration")}
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {res.data.tool_calls.map((c, i) => (
                      <tr key={`${c.created_at}-${i}`} className="border-border border-t text-sm">
                        <td className="px-4 py-3 font-mono break-all" dir="ltr">
                          {c.tool_key}
                        </td>
                        <td className="px-4 py-3">
                          <RunStatus
                            status={c.status === "ok" ? "succeeded" : "failed"}
                            errorCode={c.error_code}
                          />
                        </td>
                        <td className="px-4 py-3 text-end">{c.http_status ?? "—"}</td>
                        <td className="px-4 py-3 text-end whitespace-nowrap">{ms(c.latency_ms)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </ScrollRegion>
            )}
          </section>
        </>
      )}
    </div>
  );
}
