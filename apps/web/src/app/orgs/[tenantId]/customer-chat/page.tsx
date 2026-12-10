import type { Metadata } from "next";
import Link from "next/link";
import { headers } from "next/headers";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { PlatformIcon } from "@/components/social/platform-icon";
import { WidgetForm, embedCode } from "@/components/customer-chat/widget-form";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { AgentList, VisitorInbox, WidgetList, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("customerChat");
  return { title: t("title") };
}

/** The address people reached the site on, for the embed code. */
async function siteOrigin(): Promise<string> {
  const h = await headers();
  const host = h.get("x-forwarded-host") ?? h.get("host") ?? "";
  const local = host.startsWith("localhost") || host.startsWith("127.0.0.1");
  return `${local ? "http" : "https"}://${host}`;
}

export default async function CustomerChatPage({
  params,
}: {
  params: Promise<{ tenantId: string }>;
}) {
  const { tenantId } = await params;
  const t = await getTranslations("customerChat");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/customer-chat`;
  const origin = await siteOrigin();
  const workspaces = await loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here);
  const lists = workspaces.ok
    ? await Promise.all(
        workspaces.data.map(async (w) => {
          const ws = `/tenants/${tenantId}/workspaces/${w.id}`;
          const [widgets, inbox, agents] = await Promise.all([
            apiGet<WidgetList>(`${ws}/chat-widgets`),
            apiGet<VisitorInbox>(`${ws}/visitor-conversations`),
            apiGet<AgentList>(`${ws}/agents`),
          ]);
          return { workspace: w, widgets, inbox, agents };
        }),
      )
    : [];
  const visible = lists.filter((l) => l.widgets.ok || l.widgets.error.status !== 404);
  const notEnabled = lists.some(
    (l) => !l.widgets.ok && l.widgets.error.code === "module_not_enabled",
  );
  const credits = (n: number) => format.number(n, { maximumFractionDigits: 2 });

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/agents`}
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("back")}
        </Link>
        <h1 className="text-xl font-semibold">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
        <p className="text-text-muted max-w-prose text-sm">
          {t("channelsIntro")}{" "}
          <Link
            href={`/orgs/${tenantId}/social?tab=accounts`}
            className="text-primary underline-offset-4 hover:underline"
          >
            {t("channelsLink")}
          </Link>
        </p>
      </div>
      {!workspaces.ok ? (
        <Alert tone="danger">{te("generic")}</Alert>
      ) : notEnabled ? (
        <Alert tone="info">{t("notEnabled")}</Alert>
      ) : (
        visible.map(({ workspace, widgets, inbox, agents }) => {
          const members = agents.ok
            ? agents.data.agents
                .filter((a) => a.run_state !== "stopped")
                .map((a) => ({ id: a.id, name: a.name }))
            : [];
          return (
            <section
              key={workspace.id}
              aria-labelledby={`cc-${workspace.id}`}
              className="flex flex-col gap-4"
            >
              <h2 id={`cc-${workspace.id}`} className="text-lg font-semibold break-words">
                {workspace.name}
              </h2>

              <div className="flex flex-col gap-3">
                <h3 className="font-semibold">{t("inbox")}</h3>
                {!inbox.ok ? (
                  <Alert tone="danger">{te("generic")}</Alert>
                ) : inbox.data.conversations.length === 0 ? (
                  <p className="text-text-muted text-sm">{t("inboxEmpty")}</p>
                ) : (
                  <ul className="flex flex-col gap-2">
                    {inbox.data.conversations.map((c) => (
                      <li key={c.id}>
                        <Card className="flex flex-col gap-1">
                          <div className="flex flex-wrap items-baseline justify-between gap-2">
                            <span className="flex min-w-0 items-center gap-2">
                              <PlatformIcon platform={c.channel} />
                              <Link
                                href={`${here}/${workspace.id}/${c.id}`}
                                className="font-semibold break-words underline-offset-4 hover:underline"
                              >
                                {c.visitor_name ?? t("visitor")}
                              </Link>
                            </span>
                            <span
                              className={`rounded-ui px-2 py-0.5 text-sm ${c.status === "needs_person" ? "bg-danger-bg text-danger" : c.status === "solved" ? "bg-success-bg text-success" : "bg-surface-muted"}`}
                            >
                              {t(`status.${c.status}`)}
                            </span>
                          </div>
                          <p className="text-text-muted text-sm break-words">{c.preview}</p>
                          <p className="text-text-muted text-xs">
                            {t(`channel.${c.channel}`)}
                            {" · "}
                            {c.widget_name}
                            {" · "}
                            {format.dateTime(new Date(c.last_message_at), {
                              dateStyle: "medium",
                              timeStyle: "short",
                            })}
                            {c.taken_over_by_name
                              ? ` · ${t("handledBy", { name: c.taken_over_by_name })}`
                              : ""}
                          </p>
                        </Card>
                      </li>
                    ))}
                  </ul>
                )}
              </div>

              <div className="flex flex-col gap-3">
                <h3 className="font-semibold">{t("widgets")}</h3>
                {!widgets.ok ? (
                  <Alert tone="danger">{te("generic")}</Alert>
                ) : (
                  <>
                    {widgets.data.widgets.length === 0 ? (
                      <p className="text-text-muted text-sm">{t("widgetsEmpty")}</p>
                    ) : (
                      <ul className="flex flex-col gap-3">
                        {widgets.data.widgets.map((w) => (
                          <li key={w.id}>
                            <Card className="flex flex-col gap-3">
                              <div className="flex flex-wrap items-baseline justify-between gap-2">
                                <h4 className="font-semibold break-words">{w.name}</h4>
                                <span className="text-text-muted text-sm">
                                  {w.enabled ? t("on") : t("off")}
                                </span>
                              </div>
                              <p className="text-sm">
                                {t("answeredBy", { name: w.agent_name })}
                                {" · "}
                                {t("usedToday", {
                                  used: credits(w.used_today),
                                  cap: credits(w.daily_credit_cap),
                                })}
                              </p>
                              <p className="text-text-muted text-sm break-words">
                                {w.allowed_origins.length > 0
                                  ? t("shownOn", { sites: w.allowed_origins.join(", ") })
                                  : t("noSites")}
                              </p>
                              <div className="flex flex-col gap-1">
                                <span className="text-sm font-medium">{t("embed")}</span>
                                <code className="bg-surface-muted rounded-ui p-3 text-xs break-all">
                                  {embedCode(origin, w.public_key)}
                                </code>
                                <span className="text-text-muted text-xs">{t("embedHint")}</span>
                              </div>
                              {widgets.data.can_manage ? (
                                <details>
                                  <summary className="text-primary cursor-pointer text-sm">
                                    {t("edit")}
                                  </summary>
                                  <div className="mt-3">
                                    <WidgetForm
                                      tenantId={tenantId}
                                      workspaceId={workspace.id}
                                      agents={members}
                                      widget={w}
                                    />
                                  </div>
                                </details>
                              ) : null}
                            </Card>
                          </li>
                        ))}
                      </ul>
                    )}
                    {widgets.data.can_manage ? (
                      members.length === 0 ? (
                        <p className="text-text-muted text-sm">{t("needAgent")}</p>
                      ) : (
                        <Card className="flex flex-col gap-3">
                          <h4 className="font-semibold">{t("newWidget")}</h4>
                          <WidgetForm
                            tenantId={tenantId}
                            workspaceId={workspace.id}
                            agents={members}
                          />
                        </Card>
                      )
                    ) : null}
                  </>
                )}
              </div>
            </section>
          );
        })
      )}
    </div>
  );
}
