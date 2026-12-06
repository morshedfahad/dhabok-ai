import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { RefreshWhileActive, StartRun } from "@/components/workflows/run-actions";
import { SchedulePanel } from "@/components/workflows/schedule-panel";
import { WorkflowForm } from "@/components/workflows/workflow-form";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { AgentList, RunView, ScheduleList, WorkflowList, WorkflowView } from "@/lib/types";

import { RunStatusLabel } from "../run-status";

export const dynamic = "force-dynamic";

type Params = Promise<{ tenantId: string; workspaceId: string; workflowId: string }>;

export async function generateMetadata({ params }: { params: Params }): Promise<Metadata> {
  const { tenantId, workspaceId, workflowId } = await params;
  const t = await getTranslations("workflows");
  const res = await apiGet<WorkflowView>(
    `/tenants/${tenantId}/workspaces/${workspaceId}/workflows/${workflowId}`,
  );
  return { title: res.ok ? res.data.name : t("title") };
}

export default async function WorkflowPage({ params }: { params: Params }) {
  const { tenantId, workspaceId, workflowId } = await params;
  const t = await getTranslations("workflows");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/workflows/${workspaceId}/${workflowId}`;
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}`;
  const workflow = await loadForPage<WorkflowView>(`${base}/workflows/${workflowId}`, here);
  if (!workflow.ok) {
    return <Alert tone="danger">{te("generic")}</Alert>;
  }
  const wf = workflow.data;
  const [runs, list, agents, schedules] = await Promise.all([
    apiGet<RunView[]>(`${base}/workflows/${workflowId}/runs`),
    apiGet<WorkflowList>(`${base}/workflows`),
    wf.can_manage ? apiGet<AgentList>(`${base}/agents`) : Promise.resolve(null),
    apiGet<ScheduleList>(`${base}/workflows/${workflowId}/schedules`),
  ]);
  const rules = list.ok ? list.data.rules : null;
  const active = runs.ok && runs.data.some((r) => r.status === "queued" || r.status === "running");

  return (
    <div className="flex flex-col gap-6">
      <RefreshWhileActive active={active} every={5000} />
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/workflows`}
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("back")}
        </Link>
        <h1 className="text-xl font-semibold break-words">{wf.name}</h1>
        {wf.description ? <p className="text-text-muted break-words">{wf.description}</p> : null}
        <p className="text-sm">
          {t("stepsLine", { count: wf.steps.length })}
          {" · "}
          {t("versionLine", { version: wf.version })}
        </p>
      </div>

      {wf.can_run ? (
        <section aria-labelledby="run-title" className="flex flex-col gap-3">
          <h2 id="run-title" className="text-lg font-semibold">
            {t("runTitle")}
          </h2>
          <Card className="flex max-w-3xl flex-col gap-3">
            {rules ? (
              <p className="text-text-muted text-sm">
                {t("limits", {
                  active: format.number(rules.max_active_runs_per_org),
                  daily: format.number(rules.max_runs_per_day_per_org),
                })}
              </p>
            ) : null}
            <StartRun tenantId={tenantId} workspaceId={workspaceId} workflowId={wf.id} />
          </Card>
        </section>
      ) : null}

      <section aria-labelledby="runs-title" className="flex flex-col gap-3">
        <h2 id="runs-title" className="text-lg font-semibold">
          {t("runs")}
        </h2>
        {!runs.ok ? (
          <Alert tone="danger">{te("generic")}</Alert>
        ) : runs.data.length === 0 ? (
          <p className="text-text-muted">{t("noRuns")}</p>
        ) : (
          <ul className="flex flex-col gap-2" data-testid="run-list">
            {runs.data.map((r) => (
              <li key={r.id}>
                <Card className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex min-w-0 flex-col gap-1">
                    <Link
                      href={`/orgs/${tenantId}/workflows/${workspaceId}/runs/${r.id}`}
                      className="font-medium break-words underline-offset-4 hover:underline"
                    >
                      {format.dateTime(new Date(r.created_at), {
                        dateStyle: "medium",
                        timeStyle: "short",
                      })}
                    </Link>
                    <p className="text-text-muted text-sm break-words">
                      {t("runBy", {
                        name: r.started_by_name ?? t("formerMember"),
                        date: format.dateTime(new Date(r.created_at), { dateStyle: "medium" }),
                      })}
                    </p>
                  </div>
                  <p className="text-sm">
                    {r.schedule_id ? `${t("scheduled")} · ` : ""}
                    <RunStatusLabel status={r.status} />
                    {" · "}
                    {t("progress", { done: r.steps_done, count: r.step_count })}
                  </p>
                </Card>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section aria-labelledby="schedules-title" className="flex flex-col gap-3">
        <h2 id="schedules-title" className="text-lg font-semibold">
          {t("schedules")}
        </h2>
        {schedules.ok ? (
          <Card className="max-w-3xl">
            <SchedulePanel
              tenantId={tenantId}
              workspaceId={workspaceId}
              workflowId={wf.id}
              list={schedules.data}
            />
          </Card>
        ) : (
          <Alert tone="danger">{te("generic")}</Alert>
        )}
      </section>

      {wf.can_manage ? (
        <section aria-labelledby="edit-title" className="flex flex-col gap-3">
          <h2 id="edit-title" className="text-lg font-semibold">
            {t("edit")}
          </h2>
          {agents?.ok && rules ? (
            <Card className="max-w-3xl">
              <WorkflowForm
                key={wf.version}
                tenantId={tenantId}
                workspaceId={workspaceId}
                agents={agents.data.agents.map((a) => ({ id: a.id, name: a.name }))}
                maxSteps={rules.max_steps}
                workflow={wf}
              />
            </Card>
          ) : (
            <Alert tone="danger">{te("generic")}</Alert>
          )}
        </section>
      ) : null}
    </div>
  );
}
