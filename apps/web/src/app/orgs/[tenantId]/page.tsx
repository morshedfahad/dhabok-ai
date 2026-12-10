import { ChevronRight, FolderKanban, Target } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { HomeAsk } from "@/components/home/home-ask";
import { ApprovalActions } from "@/components/objectives/objective-actions";
import { SetupChecklist } from "@/components/home/setup-checklist";
import { CreateWorkspaceForm } from "@/components/orgs/forms";
import { Alert } from "@dhabok/ui/alert";
import { buttonVariants } from "@dhabok/ui/button";
import { Card } from "@dhabok/ui/card";
import { homeCounts } from "@/lib/home";
import { apiGet, getSession, loadForPage } from "@/lib/server-api";
import type {
  AgentList,
  ApprovalInbox,
  InvitationView,
  KnowledgeList,
  MemberView,
  WidgetList,
  CreditSummary,
  ObjectiveList,
  TenantView,
  WorkspaceView,
} from "@/lib/types";

import { ObjectiveStatusLabel } from "./objectives/status";

function Tile({ value, label, href }: { value: string; label: string; href: string }) {
  return (
    <Link
      href={href}
      className="rounded-ui border-border bg-surface hover:bg-surface-muted flex flex-col gap-1 border p-4"
    >
      <span className="text-2xl font-semibold tabular-nums">{value}</span>
      <span className="text-text-muted text-sm">{label}</span>
    </Link>
  );
}

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("orgs");
  return { title: t("tabOverview") };
}

export default async function OrgOverviewPage({
  params,
}: {
  params: Promise<{ tenantId: string }>;
}) {
  const { tenantId } = await params;
  const t = await getTranslations("orgs");
  const te = await getTranslations("errors");
  const here = `/orgs/${tenantId}`;
  const [org, workspaces] = await Promise.all([
    loadForPage<TenantView>(`/tenants/${tenantId}`, here),
    loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here),
  ]);
  const isOwner = org.ok && org.data.my_roles.includes("tenant_owner");
  const th = await getTranslations("orgHome");
  const format = await getFormatter();
  const session = await getSession();
  const all = workspaces.ok ? workspaces.data : [];
  const main = all.find((w) => w.is_default) ?? all[0];
  const [goalLists, inboxes, credits] = await Promise.all([
    Promise.all(
      all.map((w) => apiGet<ObjectiveList>(`/tenants/${tenantId}/workspaces/${w.id}/objectives`)),
    ),
    Promise.all(
      all.map((w) => apiGet<ApprovalInbox>(`/tenants/${tenantId}/workspaces/${w.id}/approvals`)),
    ),
    apiGet<CreditSummary>(`/tenants/${tenantId}/credits?limit=1&offset=0`),
  ]);
  const goals = goalLists
    .flatMap((r) => (r.ok ? r.data.objectives : []))
    .sort((a, b) => b.created_at.localeCompare(a.created_at));
  const mainGoals = main ? goalLists[all.indexOf(main)] : undefined;
  const canAsk = mainGoals?.ok === true && mainGoals.data.can_run;
  const waiting = inboxes.reduce(
    (n, r) => n + (r.ok ? r.data.items.filter((i) => i.can_decide).length : 0),
    0,
  );
  const counts = homeCounts(goals, waiting);
  const locale = await getLocale();
  const decide = inboxes.flatMap((r, i) =>
    r.ok
      ? r.data.items
          .filter((item) => item.can_decide)
          .map((item) => ({ ws: all[i]?.id ?? "", item }))
      : [],
  );
  const toConfirm = goals.filter(
    (g) => g.status === "awaiting_confirmation" && g.started_by === session?.user.id,
  );
  const ws = main ? `/tenants/${tenantId}/workspaces/${main.id}` : null;
  const [agents, docs, members, invites, widgets] =
    isOwner && ws
      ? await Promise.all([
          apiGet<AgentList>(`${ws}/agents`),
          apiGet<KnowledgeList>(`${ws}/knowledge`),
          apiGet<MemberView[]>(`/tenants/${tenantId}/members`),
          apiGet<InvitationView[]>(`/tenants/${tenantId}/invitations`),
          apiGet<WidgetList>(`${ws}/chat-widgets`),
        ])
      : [null, null, null, null, null];
  const hasGoals = goalLists.some((r) => r.ok);

  return (
    <div className="flex flex-col gap-6">
      <h1 className="text-xl font-semibold">
        {session ? th("hello", { name: session.user.display_name }) : th("title")}
      </h1>

      {canAsk && main ? <HomeAsk tenantId={tenantId} workspaceId={main.id} /> : null}

      {isOwner && agents ? (
        <SetupChecklist
          tenantId={tenantId}
          done={{
            team: agents.ok && agents.data.agents.length > 0,
            knowledge: docs?.ok === true && docs.data.documents.length > 0,
            goal: goals.length > 0,
            invite:
              (members?.ok === true && members.data.length > 1) ||
              (invites?.ok === true && invites.data.length > 0),
            chat: widgets?.ok === true && widgets.data.widgets.length > 0,
          }}
        />
      ) : null}

      {hasGoals || credits.ok ? (
        <section aria-label={th("summary")} className="grid grid-cols-2 gap-3 md:grid-cols-4">
          {hasGoals ? (
            <>
              <Tile
                value={format.number(counts.approvals + counts.toConfirm)}
                label={th("needYou")}
                href={`${here}/approvals`}
              />
              <Tile
                value={format.number(counts.running)}
                label={th("running")}
                href={`${here}/objectives`}
              />
              <Tile
                value={format.number(counts.done)}
                label={th("done")}
                href={`${here}/artifacts`}
              />
            </>
          ) : null}
          {credits.ok ? (
            <Tile
              value={format.number(Number(credits.data.balance), { maximumFractionDigits: 0 })}
              label={th("credits")}
              href={`${here}/credits`}
            />
          ) : null}
        </section>
      ) : null}

      {decide.length > 0 || toConfirm.length > 0 ? (
        <section aria-labelledby="waiting-title" className="flex flex-col gap-3">
          <h2 id="waiting-title" className="text-lg font-semibold">
            {th("waitingTitle")}
          </h2>
          <ul className="flex flex-col gap-3">
            {toConfirm.slice(0, 3).map((g) => (
              <li key={g.id}>
                <Card className="flex flex-wrap items-center justify-between gap-3">
                  <span className="flex min-w-0 flex-col gap-1">
                    <span className="text-text-muted text-sm">{th("planReady")}</span>
                    <span className="line-clamp-2 font-medium break-words">{g.goal}</span>
                  </span>
                  <Link
                    href={`${here}/objectives/${g.workspace_id}/${g.id}`}
                    className={buttonVariants({ size: "sm" })}
                  >
                    {th("reviewPlan")}
                  </Link>
                </Card>
              </li>
            ))}
            {decide.slice(0, 3).map(({ ws, item }) => (
              <li key={item.approval.id}>
                <Card className="flex flex-col gap-2">
                  <span className="text-text-muted text-sm">{th("approvalNeeded")}</span>
                  <p className="font-medium break-words">
                    {item.approval.tool_name[locale] ??
                      item.approval.tool_name.en ??
                      item.approval.tool_key}
                    <span className="text-text-muted font-normal"> · {item.task_title}</span>
                  </p>
                  <Link
                    href={`${here}/objectives/${ws}/${item.objective_id}`}
                    className="text-primary line-clamp-2 w-fit text-sm break-words underline-offset-4 hover:underline"
                  >
                    {item.goal}
                  </Link>
                  <ApprovalActions
                    tenantId={tenantId}
                    workspaceId={ws}
                    objectiveId={item.objective_id}
                    approval={item.approval}
                  />
                </Card>
              </li>
            ))}
          </ul>
          {decide.length > 3 ? (
            <Link
              href={`${here}/approvals`}
              className="text-primary w-fit text-sm underline underline-offset-4"
            >
              {th("allApprovals", { n: decide.length })}
            </Link>
          ) : null}
        </section>
      ) : null}

      {goals.length > 0 ? (
        <section aria-labelledby="recent-goals" className="flex flex-col gap-3">
          <div className="flex items-baseline justify-between gap-3">
            <h2 id="recent-goals" className="text-lg font-semibold">
              {th("recent")}
            </h2>
            <Link
              href={`${here}/objectives`}
              className="text-primary text-sm underline underline-offset-4"
            >
              {th("allGoals")}
            </Link>
          </div>
          <ul className="rounded-ui border-border bg-surface divide-border divide-y border">
            {goals.slice(0, 5).map((g) => (
              <li key={g.id}>
                <Link
                  href={`${here}/objectives/${g.workspace_id}/${g.id}`}
                  className="hover:bg-surface-muted flex items-start gap-3 p-4"
                >
                  <Target aria-hidden="true" className="text-primary mt-0.5 size-5 shrink-0" />
                  <span className="flex min-w-0 flex-1 flex-col gap-1">
                    <span className="line-clamp-2 font-medium break-words">{g.goal}</span>
                    <span className="text-sm">
                      <ObjectiveStatusLabel status={g.status} />
                    </span>
                  </span>
                  <ChevronRight aria-hidden="true" className="text-text-muted size-5 shrink-0" />
                </Link>
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      <h2 className="text-lg font-semibold">{t("workspaces")}</h2>
      {!workspaces.ok ? (
        <Alert tone="danger">{te("generic")}</Alert>
      ) : (
        <ul className="grid gap-3 md:grid-cols-2">
          {workspaces.data.map((ws) => (
            <li key={ws.id}>
              <Link
                href={`${here}/workspaces/${ws.id}`}
                className="rounded-ui border-border bg-surface hover:bg-surface-muted flex items-center gap-4 border p-4"
              >
                <FolderKanban aria-hidden="true" className="text-primary size-6 shrink-0" />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate font-semibold">{ws.name}</span>
                  {ws.is_default ? (
                    <span className="text-text-muted text-sm">{t("defaultWorkspace")}</span>
                  ) : null}
                </span>
                <ChevronRight aria-hidden="true" className="text-text-muted size-5 shrink-0" />
              </Link>
            </li>
          ))}
        </ul>
      )}
      {isOwner ? (
        <Card>
          <h2 className="mb-4 text-lg font-semibold">{t("newWorkspace")}</h2>
          <CreateWorkspaceForm tenantId={tenantId} />
        </Card>
      ) : null}
    </div>
  );
}
