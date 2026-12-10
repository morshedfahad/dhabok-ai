import { MemberAvatar } from "@/components/agents/member-avatar";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { buttonVariants } from "@dhabok/ui/button";
import { Card } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import { AgentForm, RestoreButton } from "@/components/agents/agent-form";
import { AgentMemory } from "@/components/agents/agent-memory";
import { TeamControls } from "@/components/agents/team-controls";
import { apiGet, loadForPage } from "@/lib/server-api";
import { getSite } from "@/lib/site";
import type { AgentList, AgentOptions, AgentVersionView, AgentView, MemoryList } from "@/lib/types";

export const dynamic = "force-dynamic";

type Params = Promise<{ tenantId: string; workspaceId: string; agentId: string }>;

export async function generateMetadata({ params }: { params: Params }): Promise<Metadata> {
  const { tenantId, workspaceId, agentId } = await params;
  const res = await apiGet<AgentView>(
    `/tenants/${tenantId}/workspaces/${workspaceId}/agents/${agentId}`,
  );
  const t = await getTranslations("agents");
  return { title: res.ok ? res.data.name : t("title") };
}

export default async function AgentPage({ params }: { params: Params }) {
  const { tenantId, workspaceId, agentId } = await params;
  const t = await getTranslations("agents");
  const tc = await getTranslations("chat");
  const format = await getFormatter();
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/agents/${agentId}`;
  const here = `/orgs/${tenantId}/agents/${workspaceId}/${agentId}`;
  const [agent, versions, options, memory, team] = await Promise.all([
    loadForPage<AgentView>(base, here),
    loadForPage<AgentVersionView[]>(`${base}/versions`, here),
    apiGet<AgentOptions>(`/tenants/${tenantId}/agent-options`),
    apiGet<MemoryList>(`${base}/memories`),
    apiGet<AgentList>(`/tenants/${tenantId}/workspaces/${workspaceId}/agents`),
  ]);
  const tt = await getTranslations("team");
  const tm = await getTranslations("memory");
  if (!agent.ok) {
    return <Alert tone="danger">{t("unavailable")}</Alert>;
  }
  const a = agent.data;
  const locale = await getLocale();
  const fallback = (await getSite()).defaultLanguage;
  const tools = options.ok
    ? options.data.tools.map((x) => ({
        id: x.id,
        name: pickText(x.name, locale, fallback),
        summary: pickText(x.summary, locale, fallback),
      }))
    : [];
  const capabilities = options.ok
    ? options.data.capabilities.map((c) => ({
        key: c.key,
        name: pickText(c.name, locale, fallback),
        description: pickText(c.description, locale, fallback),
        requires_approval: c.requires_approval,
      }))
    : [];
  const capabilityName = (key: string) => capabilities.find((c) => c.key === key)?.name ?? key;
  const modelText = (v: { model_id?: string | null; model_name?: string | null }) =>
    v.model_id
      ? (v.model_name ?? t("unknownModel"))
      : t("defaultModel", { name: v.model_name ?? t("noDefault") });

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/agents`}
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("back")}
        </Link>
        <div className="flex items-center gap-3">
          <MemberAvatar id={a.id} name={a.name} size="lg" />
          <h1 className="text-xl font-semibold break-words">{a.name}</h1>
        </div>
        <p className="text-text-muted text-sm">
          {t("versionLine", { version: a.version })}
          {" · "}
          {t("updated", { date: format.dateTime(new Date(a.updated_at), { dateStyle: "medium" }) })}
        </p>
        {a.can_chat ? (
          <div>
            <Link href={`${here}/chat`} className={buttonVariants()}>
              {tc("chatButton")}
            </Link>
          </div>
        ) : null}
      </div>

      <section aria-labelledby="team-title" className="flex max-w-3xl flex-col gap-3">
        <h2 id="team-title" className="text-lg font-semibold">
          {tt("title")}
        </h2>
        <Card>
          <TeamControls
            tenantId={tenantId}
            workspaceId={workspaceId}
            agent={a}
            others={
              team.ok
                ? team.data.agents.map((x) => ({ id: x.id, name: x.name, run_state: x.run_state }))
                : []
            }
          />
        </Card>
      </section>

      {a.model_unavailable ? (
        <Alert tone="info">{t("modelOffWarning", { name: a.model_name ?? "" })}</Alert>
      ) : null}

      <Card className="max-w-3xl">
        <h2 className="mb-4 text-lg font-semibold">{t("setup")}</h2>
        {a.can_manage && options.ok ? (
          <AgentForm
            key={a.version}
            tenantId={tenantId}
            workspaceId={workspaceId}
            models={options.data.models}
            knowledge={options.data.knowledge}
            tools={tools}
            capabilities={capabilities}
            agent={a}
          />
        ) : (
          <dl className="flex flex-col gap-3">
            <div>
              <dt className="text-sm font-medium">{t("description")}</dt>
              <dd className="text-text-muted break-words">{a.description || t("none")}</dd>
            </div>
            <div>
              <dt className="text-sm font-medium">{t("role")}</dt>
              <dd className="text-text-muted break-words">{a.role || t("none")}</dd>
            </div>
            <div>
              <dt className="text-sm font-medium">{t("capabilities")}</dt>
              <dd className="text-text-muted break-words">
                {a.capability_keys.length > 0
                  ? a.capability_keys.map(capabilityName).join(", ")
                  : t("none")}
              </dd>
            </div>
            <div>
              <dt className="text-sm font-medium">{t("model")}</dt>
              <dd className="text-text-muted">{modelText(a)}</dd>
            </div>
            <div>
              <dt className="text-sm font-medium">{t("knowledge")}</dt>
              <dd className="text-text-muted">
                {a.use_knowledge ? t("knowledgeOn") : t("knowledgeOff")}
              </dd>
            </div>
            <div>
              <dt className="text-sm font-medium">{t("instructions")}</dt>
              <dd className="bg-surface-muted rounded-ui p-3 text-sm break-words whitespace-pre-wrap">
                {a.instructions}
              </dd>
            </div>
          </dl>
        )}
      </Card>

      <section aria-labelledby="history-title" className="flex max-w-3xl flex-col gap-3">
        <h2 id="history-title" className="text-lg font-semibold">
          {t("history")}
        </h2>
        <p className="text-text-muted text-sm">{t("historyIntro")}</p>
        {!versions.ok ? (
          <Alert tone="danger">{t("unavailable")}</Alert>
        ) : (
          <ol className="flex flex-col gap-3">
            {versions.data.map((v) => (
              <li key={v.version}>
                <Card className="flex flex-col gap-2">
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="flex flex-col gap-1">
                      <h3 className="font-semibold">
                        {t("versionLine", { version: v.version })}
                        {v.version === a.version ? (
                          <span className="rounded-ui bg-success-bg text-success ms-2 px-2 py-0.5 text-sm font-normal">
                            {t("current")}
                          </span>
                        ) : null}
                      </h3>
                      <p className="text-text-muted text-sm">
                        {t("savedBy", {
                          name: v.created_by_name ?? t("formerMember"),
                          date: format.dateTime(new Date(v.created_at), {
                            dateStyle: "medium",
                            timeStyle: "short",
                          }),
                        })}
                        {v.restored_from
                          ? ` · ${t("restoredFrom", { version: v.restored_from })}`
                          : ""}
                      </p>
                      <p className="text-sm">
                        {t("model")}: {modelText(v)}
                        {v.use_knowledge ? ` · ${t("knowledgeOn")}` : ""}
                      </p>
                    </div>
                    {a.can_manage && v.version !== a.version ? (
                      <RestoreButton
                        tenantId={tenantId}
                        workspaceId={workspaceId}
                        agentId={a.id}
                        version={v.version}
                      />
                    ) : null}
                  </div>
                  <details>
                    <summary className="text-primary cursor-pointer text-sm">
                      {t("showInstructions")}
                    </summary>
                    <p className="bg-surface-muted rounded-ui mt-2 p-3 text-sm break-words whitespace-pre-wrap">
                      {v.instructions}
                    </p>
                  </details>
                </Card>
              </li>
            ))}
          </ol>
        )}
      </section>
      {memory.ok ? (
        <section aria-labelledby="memory-title" className="flex max-w-3xl flex-col gap-3">
          <h2 id="memory-title" className="text-lg font-semibold">
            {tm("title")}
          </h2>
          <AgentMemory
            tenantId={tenantId}
            workspaceId={workspaceId}
            agentId={agentId}
            list={memory.data}
          />
        </section>
      ) : null}
    </div>
  );
}
