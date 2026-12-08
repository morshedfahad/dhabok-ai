import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import { getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import { AgentForm } from "@/components/agents/agent-form";
import { loadForPage } from "@/lib/server-api";
import { getSite } from "@/lib/site";
import type { AgentList, AgentOptions, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("agents");
  return { title: t("newTitle") };
}

export default async function NewAgentPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<{ workspace?: string }>;
}) {
  const { tenantId } = await params;
  const { workspace: workspaceId } = await searchParams;
  if (!workspaceId || !/^[0-9a-f-]{36}$/i.test(workspaceId)) notFound();
  const t = await getTranslations("agents");
  const locale = await getLocale();
  const fallback = (await getSite()).defaultLanguage;
  const here = `/orgs/${tenantId}/agents/new?workspace=${workspaceId}`;
  const [workspace, list, options] = await Promise.all([
    loadForPage<WorkspaceView>(`/tenants/${tenantId}/workspaces/${workspaceId}`, here),
    loadForPage<AgentList>(`/tenants/${tenantId}/workspaces/${workspaceId}/agents`, here),
    loadForPage<AgentOptions>(`/tenants/${tenantId}/agent-options`, here),
  ]);
  if (list.ok && !list.data.can_manage) notFound();
  const templates = options.ok
    ? options.data.templates.map((tpl) => ({
        id: tpl.id,
        name: pickText(tpl.name, locale, fallback),
        description: pickText(tpl.description, locale, fallback),
        instructions: tpl.instructions,
        model_id: tpl.model_id ?? null,
      }))
    : [];

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/agents`}
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("back")}
        </Link>
        <h1 className="text-xl font-semibold break-words">
          {workspace.ok ? t("newIn", { workspace: workspace.data.name }) : t("newTitle")}
        </h1>
      </div>
      {!options.ok ? (
        <Alert tone="danger">{t("unavailable")}</Alert>
      ) : (
        <Card className="max-w-3xl">
          <AgentForm
            tenantId={tenantId}
            workspaceId={workspaceId}
            models={options.data.models}
            knowledge={options.data.knowledge}
            tools={options.data.tools.map((x) => ({
              id: x.id,
              name: pickText(x.name, locale, fallback),
              summary: pickText(x.summary, locale, fallback),
            }))}
            capabilities={options.data.capabilities.map((c) => ({
              key: c.key,
              name: pickText(c.name, locale, fallback),
              description: pickText(c.description, locale, fallback),
              requires_approval: c.requires_approval,
            }))}
            templates={templates}
          />
        </Card>
      )}
    </div>
  );
}
