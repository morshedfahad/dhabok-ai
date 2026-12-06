import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { ToolsUsed } from "@/components/tools/tools-used";
import { CancelRun, RefreshWhileActive } from "@/components/workflows/run-actions";
import { loadForPage } from "@/lib/server-api";
import type { RunDetail } from "@/lib/types";

import { RunStatusLabel, runErrorKey } from "../../run-status";

export const dynamic = "force-dynamic";

type Params = Promise<{ tenantId: string; workspaceId: string; runId: string }>;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("workflows");
  return { title: t("runs") };
}

export default async function RunPage({ params }: { params: Params }) {
  const { tenantId, workspaceId, runId } = await params;
  const t = await getTranslations("workflows");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/workflows/${workspaceId}/runs/${runId}`;
  const res = await loadForPage<RunDetail>(
    `/tenants/${tenantId}/workspaces/${workspaceId}/workflow-runs/${runId}`,
    here,
  );
  if (!res.ok) return <Alert tone="danger">{te("generic")}</Alert>;
  const { run, steps, can_cancel } = res.data;
  const active = run.status === "queued" || run.status === "running";

  return (
    <div className="flex flex-col gap-6">
      <RefreshWhileActive active={active} />
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/workflows/${workspaceId}/${run.workflow_id}`}
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("backTo", { name: run.workflow_name })}
        </Link>
        <h1 className="text-xl font-semibold break-words">
          {t("runPageTitle", { name: run.workflow_name })}
        </h1>
        <p className="text-sm" aria-live="polite">
          <RunStatusLabel status={run.status} />
          {" · "}
          {t("progress", { done: run.steps_done, count: run.step_count })}
          {" · "}
          {t("versionLine", { version: run.version })}
        </p>
        <p className="text-text-muted text-sm">
          {t("runBy", {
            name: run.started_by_name ?? t("formerMember"),
            date: format.dateTime(new Date(run.created_at), {
              dateStyle: "medium",
              timeStyle: "short",
            }),
          })}
        </p>
        {can_cancel ? (
          <CancelRun tenantId={tenantId} workspaceId={workspaceId} runId={run.id} />
        ) : null}
      </div>

      {run.status === "failed" ? (
        <Alert tone="danger">{t(runErrorKey(run.error_code))}</Alert>
      ) : null}

      {run.status === "succeeded" && run.output ? (
        <section aria-labelledby="output-title" className="flex flex-col gap-2">
          <h2 id="output-title" className="text-lg font-semibold">
            {t("output")}
          </h2>
          <Card>
            <p className="break-words whitespace-pre-wrap" data-testid="run-output">
              {run.output}
            </p>
          </Card>
        </section>
      ) : null}

      <section aria-labelledby="input-title" className="flex flex-col gap-2">
        <h2 id="input-title" className="text-lg font-semibold">
          {t("input")}
        </h2>
        <Card>
          <p className="break-words whitespace-pre-wrap">{run.input || "—"}</p>
        </Card>
      </section>

      <section aria-labelledby="steps-title" className="flex flex-col gap-3">
        <h2 id="steps-title" className="text-lg font-semibold">
          {t("steps")}
        </h2>
        <ol className="flex flex-col gap-3">
          {steps.map((s) => (
            <li key={s.position}>
              <Card className="flex flex-col gap-3">
                <div className="flex flex-wrap items-baseline justify-between gap-2">
                  <h3 className="font-semibold break-words">
                    {t("step", { n: s.position })} · {s.agent_name}
                  </h3>
                  <p className="text-text-muted text-sm">
                    {t("stepMeta", {
                      tokens: format.number(s.input_tokens + s.output_tokens),
                      seconds: format.number(s.latency_ms / 1000, { maximumFractionDigits: 1 }),
                    })}
                  </p>
                </div>
                <details>
                  <summary className="cursor-pointer text-sm font-medium">{t("stepInput")}</summary>
                  <p className="text-text-muted mt-2 text-sm break-words whitespace-pre-wrap">
                    {s.input}
                  </p>
                </details>
                {s.status === "failed" ? (
                  <p className="text-danger text-sm">{t(runErrorKey(s.error_code))}</p>
                ) : (
                  <div className="flex flex-col gap-1">
                    <p className="text-sm font-medium">{t("stepOutput")}</p>
                    <p className="break-words whitespace-pre-wrap">{s.output}</p>
                  </div>
                )}
                <ToolsUsed tools={s.tools_used} />
              </Card>
            </li>
          ))}
        </ol>
        {active ? <p className="text-text-muted text-sm">{t("waitingSteps")}</p> : null}
      </section>
    </div>
  );
}
