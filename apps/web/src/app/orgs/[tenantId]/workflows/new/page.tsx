import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import { getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import { WorkflowForm } from "@/components/workflows/workflow-form";
import { apiGet, loadForPage } from "@/lib/server-api";
import { getSite } from "@/lib/site";
import type { AgentList, WorkflowList, WorkflowTemplateChoice, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("workflows");
  return { title: t("newTitle") };
}

export default async function NewWorkflowPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<{ workspace?: string }>;
}) {
  const { tenantId } = await params;
  const { workspace: workspaceId } = await searchParams;
  if (!workspaceId || !/^[0-9a-f-]{36}$/i.test(workspaceId)) notFound();
  const t = await getTranslations("workflows");
  const te = await getTranslations("errors");
  const here = `/orgs/${tenantId}/workflows/new?workspace=${workspaceId}`;
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}`;
  const [workspace, list, agents, offered] = await Promise.all([
    loadForPage<WorkspaceView>(base, here),
    loadForPage<WorkflowList>(`${base}/workflows`, here),
    loadForPage<AgentList>(`${base}/agents`, here),
    apiGet<WorkflowTemplateChoice[]>(`${base}/workflow-templates`),
  ]);
  if (list.ok && !list.data.can_manage) notFound();
  const locale = await getLocale();
  const fallback = (await getSite()).defaultLanguage;
  const templates = offered.ok
    ? offered.data.map((tpl) => ({
        id: tpl.id,
        name: pickText(tpl.name, locale, fallback),
        description: pickText(tpl.description, locale, fallback),
        steps: tpl.steps,
      }))
    : [];

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/workflows`}
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("back")}
        </Link>
        <h1 className="text-xl font-semibold break-words">
          {workspace.ok ? t("newIn", { workspace: workspace.data.name }) : t("newTitle")}
        </h1>
      </div>
      {!list.ok || !agents.ok ? (
        <Alert tone="danger">{te("generic")}</Alert>
      ) : agents.data.agents.length === 0 ? (
        <Alert tone="info">{t("noAgents")}</Alert>
      ) : (
        <Card className="max-w-3xl">
          <WorkflowForm
            tenantId={tenantId}
            workspaceId={workspaceId}
            agents={agents.data.agents.map((a) => ({ id: a.id, name: a.name }))}
            maxSteps={list.data.rules.max_steps}
            templates={templates}
          />
        </Card>
      )}
    </div>
  );
}
