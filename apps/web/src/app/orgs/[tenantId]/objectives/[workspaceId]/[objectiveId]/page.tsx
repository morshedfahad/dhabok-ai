import { stepProgress } from "@/lib/home";
import { MemberAvatar } from "@/components/agents/member-avatar";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { AskForChanges, HireRequest } from "@/components/objectives/conversation";
import { ApprovalActions, ObjectiveActions } from "@/components/objectives/objective-actions";
import { StepThread } from "@/components/objectives/step-thread";
import { RefreshWhileActive } from "@/components/workflows/run-actions";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { AgentList, ApprovalView, ArtifactList, ObjectiveDetail, PlanTask } from "@/lib/types";

import { ObjectiveStatusLabel, objectiveErrorKey, taskStateKey } from "../../status";

export const dynamic = "force-dynamic";

type Params = Promise<{ tenantId: string; workspaceId: string; objectiveId: string }>;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("objectives");
  return { title: t("detailTitle") };
}

function List({ title, items }: { title: string; items: string[] }) {
  if (items.length === 0) return null;
  return (
    <div className="flex flex-col gap-1">
      <h3 className="font-semibold">{title}</h3>
      <ul className="list-disc ps-5 text-sm">
        {items.map((item, i) => (
          <li key={i} className="break-words">
            {item}
          </li>
        ))}
      </ul>
    </div>
  );
}

export default async function ObjectivePage({ params }: { params: Params }) {
  const { tenantId, workspaceId, objectiveId } = await params;
  const t = await getTranslations("objectives");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/objectives/${workspaceId}/${objectiveId}`;
  const res = await loadForPage<ObjectiveDetail>(
    `/tenants/${tenantId}/workspaces/${workspaceId}/objectives/${objectiveId}`,
    here,
  );
  if (!res.ok) return <Alert tone="danger">{te("generic")}</Alert>;
  const results = await apiGet<ArtifactList>(
    `/tenants/${tenantId}/workspaces/${workspaceId}/artifacts?objective_id=${objectiveId}&archived=true`,
  );
  const d = res.data;
  const o = d.objective;
  const team =
    d.tasks.length > 0
      ? await apiGet<AgentList>(`/tenants/${tenantId}/workspaces/${workspaceId}/agents`)
      : null;
  const members =
    team?.ok === true
      ? team.data.agents
          .filter((x) => x.run_state !== "stopped")
          .map((x) => ({ id: x.id, name: x.name }))
      : [];
  const newMembers = [
    ...new Set(
      (d.plan?.tasks ?? []).flatMap((task) =>
        "create" in task.agent ? [task.agent.create.name] : [],
      ),
    ),
  ];
  const agentName = (id: string) => d.agents.find((a) => a.id === id)?.name ?? t("agentGone");
  const who = (task: PlanTask) =>
    "use" in task.agent
      ? t("agentUse", { name: agentName(task.agent.use) })
      : t("agentCreate", { name: task.agent.create.name });
  const credits = (n: number) => format.number(n, { maximumFractionDigits: 2 });
  const locale = await getLocale();
  const toolName = (a: ApprovalView) => a.tool_name[locale] ?? a.tool_name.en ?? a.tool_key;
  const taskTitle = (id: string) => d.tasks.find((x) => x.id === id)?.title ?? "";
  const when = (iso: string) =>
    format.dateTime(new Date(iso), { dateStyle: "medium", timeStyle: "short" });

  return (
    <div className="flex flex-col gap-6">
      <RefreshWhileActive
        active={o.status === "planning" || o.status === "running" || o.status === "waiting"}
      />
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/objectives`}
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("back")}
        </Link>
        <h1 className="text-xl font-semibold">{t("detailTitle")}</h1>
        <p className="text-sm" aria-live="polite">
          <ObjectiveStatusLabel status={o.status} />
          {o.plan_version > 0 ? ` · ${t("planVersion", { version: o.plan_version })}` : ""}
          {" · "}
          {o.budget === null
            ? t("spentNoBudget", { spent: credits(o.spent) })
            : t("spentOfBudget", { spent: credits(o.spent), budget: credits(o.budget) })}
        </p>
        <p className="text-text-muted text-sm">
          {t("startedBy", {
            name: o.started_by_name ?? t("formerMember"),
            date: format.dateTime(new Date(o.created_at), {
              dateStyle: "medium",
              timeStyle: "short",
            }),
          })}
        </p>
        <ObjectiveActions tenantId={tenantId} workspaceId={workspaceId} detail={d} />
      </div>

      <section aria-labelledby="talk-title" className="flex max-w-3xl flex-col gap-3">
        <h2 id="talk-title" className="sr-only">
          {t("conversation")}
        </h2>
        <ol className="flex flex-col gap-3">
          <li>
            <Card className="flex flex-col gap-1">
              <p className="text-text-muted text-xs font-medium">{t("you")}</p>
              <p className="break-words whitespace-pre-wrap">{o.goal}</p>
            </Card>
          </li>
          {d.messages.map((m) => (
            <li key={m.id} className={m.author === "ceo" ? "sm:ms-8" : undefined}>
              <Card
                className={`flex flex-col gap-1 ${m.author === "ceo" ? "bg-surface-muted" : ""}`}
              >
                <p className="text-text-muted text-xs font-medium">
                  {m.author === "ceo"
                    ? t("ceoSays", { version: m.plan_version ?? 1 })
                    : (m.author_name ?? t("you"))}
                  {" · "}
                  {format.dateTime(new Date(m.created_at), {
                    dateStyle: "medium",
                    timeStyle: "short",
                  })}
                </p>
                <p className="break-words whitespace-pre-wrap">{m.body}</p>
              </Card>
            </li>
          ))}
        </ol>
        {d.can_replan ? (
          <AskForChanges tenantId={tenantId} workspaceId={workspaceId} objectiveId={o.id} />
        ) : null}
      </section>

      {o.status === "planning" ? <Alert tone="info">{t("planningNow")}</Alert> : null}
      {o.status === "failed" ? (
        <Alert tone="danger">
          {t(objectiveErrorKey(o.error_code))}
          {d.issues.length > 0 ? (
            <ul className="mt-2 list-disc ps-5 text-sm">
              {d.issues.slice(0, 10).map((i, n) => (
                <li key={n} className="break-words">
                  {i.at}: {i.problem}
                </li>
              ))}
            </ul>
          ) : null}
        </Alert>
      ) : null}
      {o.status === "awaiting_confirmation" ? (
        <Alert tone="info">
          {o.autonomy < 2 ? t("suggestOnly") : t("reviewPlan")}
          {d.needs_agent_manage ? ` ${t("needsAgentManage")}` : ""}
        </Alert>
      ) : null}
      {o.status === "awaiting_confirmation" && d.hires && newMembers.length > 0 ? (
        <Card className="max-w-3xl">
          <HireRequest
            tenantId={tenantId}
            workspaceId={workspaceId}
            objectiveId={objectiveId}
            names={newMembers}
            canDecide={d.can_replan}
          />
        </Card>
      ) : null}
      {o.status === "confirmed" ? <Alert tone="success">{t("confirmedNote")}</Alert> : null}
      {o.status === "running" ? <Alert tone="info">{t("runningNote")}</Alert> : null}
      {o.status === "waiting" ? <Alert tone="info">{t("waitingNote")}</Alert> : null}

      {results.ok && results.data.artifacts.length > 0 ? (
        <section aria-labelledby="results-title" className="flex flex-col gap-3">
          <h2 id="results-title" className="text-lg font-semibold">
            {t("results")}
          </h2>
          <ul className="flex flex-col gap-1">
            {results.data.artifacts.map((a) => (
              <li key={a.id} className="text-sm">
                <Link
                  href={`/orgs/${tenantId}/artifacts/${workspaceId}/${a.id}`}
                  className="text-primary font-medium break-words underline-offset-4 hover:underline"
                >
                  {a.name}
                </Link>
                {a.agent_name ? <span className="text-text-muted"> · {a.agent_name}</span> : null}
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      {d.approvals.length > 0 ? (
        <section aria-labelledby="approvals-title" className="flex flex-col gap-3">
          <h2 id="approvals-title" className="text-lg font-semibold">
            {t("approvals")}
          </h2>
          {d.can_decide ? <Alert tone="info">{t("approvalsNote")}</Alert> : null}
          <ul className="flex flex-col gap-3">
            {d.approvals.map((a) => (
              <li key={a.id}>
                <Card className="flex flex-col gap-2">
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <h3 className="font-semibold break-words">
                      {t("approvalAsk", { task: taskTitle(a.task_id), tool: toolName(a) })}
                    </h3>
                    <span className="text-text-muted text-sm">
                      {t(`approvalStatus.${a.status}`)}
                    </span>
                  </div>
                  <p className="text-sm">{t("approvalSends")}</p>
                  <pre className="bg-surface-muted overflow-x-auto rounded p-2 text-xs break-words whitespace-pre-wrap">
                    {JSON.stringify(a.arguments, null, 2)}
                  </pre>
                  {a.status === "pending" ? (
                    <>
                      <p className="text-text-muted text-xs">
                        {t("approvalExpires", { date: when(a.expires_at) })}
                      </p>
                      {d.can_decide ? (
                        <ApprovalActions
                          tenantId={tenantId}
                          workspaceId={workspaceId}
                          objectiveId={o.id}
                          approval={a}
                        />
                      ) : null}
                    </>
                  ) : a.decided_by_name ? (
                    <p className="text-text-muted text-xs">
                      {t("approvalDecided", {
                        decision: t(`approvalStatus.${a.status}`),
                        name: a.decided_by_name,
                      })}
                    </p>
                  ) : null}
                </Card>
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      {d.plan ? (
        <section aria-labelledby="plan-title" className="flex flex-col gap-3">
          <h2 id="plan-title" className="text-lg font-semibold">
            {t("plan")}
          </h2>
          <Card className="flex flex-col gap-4">
            {d.plan.understanding ? (
              <p className="break-words whitespace-pre-wrap">{d.plan.understanding}</p>
            ) : null}
            <List title={t("requirements")} items={d.plan.requirements} />
            <List title={t("deliverables")} items={d.plan.deliverables} />
            <List title={t("risks")} items={d.plan.risks} />
          </Card>
          {d.tasks.length === 0 ? (
            <ol className="flex flex-col gap-3">
              {d.plan.tasks.map((task, n) => (
                <li key={task.key}>
                  <Card className="flex flex-col gap-2">
                    <h3 className="font-semibold break-words">
                      {n + 1}. {task.title}
                    </h3>
                    <p className="text-sm">{who(task)}</p>
                    <p className="text-text-muted text-sm break-words whitespace-pre-wrap">
                      {task.instruction}
                    </p>
                    <p className="text-text-muted text-xs">
                      {task.depends_on.length > 0
                        ? t("after", { tasks: task.depends_on.join(", ") })
                        : t("noDependencies")}
                      {task.estimated_credits !== null
                        ? ` · ${t("estimate", { credits: credits(task.estimated_credits) })}`
                        : ""}
                      {task.capabilities.length > 0 ? ` · ${task.capabilities.join(", ")}` : ""}
                    </p>
                  </Card>
                </li>
              ))}
            </ol>
          ) : null}
        </section>
      ) : null}

      {d.tasks.length > 0 ? (
        <section aria-labelledby="tasks-title" className="flex flex-col gap-3">
          <h2 id="tasks-title" className="text-lg font-semibold">
            {t("tasks")}
          </h2>
          {(() => {
            const p = stepProgress(d.tasks.map((x) => x.state));
            return (
              <div className="flex flex-col gap-1">
                <p className="text-text-muted text-sm">
                  {t("progress", { done: p.completed, total: p.total })}
                </p>
                <div
                  role="progressbar"
                  aria-label={t("tasks")}
                  aria-valuemin={0}
                  aria-valuemax={p.total}
                  aria-valuenow={p.finished}
                  className="bg-surface-muted h-2 overflow-hidden rounded-full"
                >
                  <div
                    className="bg-primary h-full transition-[width] duration-500 motion-reduce:transition-none"
                    style={{ width: `${p.total ? (p.finished / p.total) * 100 : 0}%` }}
                  />
                </div>
              </div>
            );
          })()}
          <ol className="flex flex-col gap-3">
            {d.tasks.map((task) => (
              <li key={task.id}>
                <Card className="flex flex-col gap-2">
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <h3 className="font-semibold break-words">
                      {task.position}. {task.title}
                    </h3>
                    <span className="text-text-muted text-sm">{t(taskStateKey(task.state))}</span>
                  </div>
                  <p className="text-sm">
                    {task.agent_id ? (
                      <Link
                        href={`/orgs/${tenantId}/agents/${workspaceId}/${task.agent_id}`}
                        className="text-primary inline-flex items-center gap-2 underline-offset-4 hover:underline"
                      >
                        <MemberAvatar id={task.agent_id} name={task.agent_name ?? ""} size="sm" />
                        {task.agent_name}
                      </Link>
                    ) : (
                      t("agentGone")
                    )}
                    {" · "}
                    {task.agent_created ? t("agentCreated") : t("agentReused")}
                  </p>
                  <p className="text-text-muted text-sm break-words whitespace-pre-wrap">
                    {task.instruction}
                  </p>
                  {task.depends_on.length > 0 ? (
                    <p className="text-text-muted text-xs">
                      {t("after", { tasks: task.depends_on.join(", ") })}
                    </p>
                  ) : null}
                  {task.error_code ? (
                    <p className="text-danger text-sm">{t(objectiveErrorKey(task.error_code))}</p>
                  ) : null}
                  {task.output ? (
                    <details data-testid="task-result">
                      <summary className="text-primary cursor-pointer text-sm">
                        {t("result")}
                      </summary>
                      <p className="mt-2 text-sm break-words whitespace-pre-wrap">{task.output}</p>
                    </details>
                  ) : null}
                  <StepThread
                    tenantId={tenantId}
                    workspaceId={workspaceId}
                    objectiveId={objectiveId}
                    taskId={task.id}
                    state={task.state}
                    agentId={task.agent_id ?? null}
                    members={members}
                  />
                </Card>
              </li>
            ))}
          </ol>
        </section>
      ) : null}
    </div>
  );
}
