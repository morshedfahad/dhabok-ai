import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { ConversationActions } from "@/components/customer-chat/conversation-actions";
import { RefreshWhileActive } from "@/components/workflows/run-actions";
import { loadForPage } from "@/lib/server-api";
import type { VisitorConversation } from "@/lib/types";

export const dynamic = "force-dynamic";

type Params = Promise<{ tenantId: string; workspaceId: string; conversationId: string }>;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("customerChat");
  return { title: t("conversation") };
}

export default async function ConversationPage({ params }: { params: Params }) {
  const { tenantId, workspaceId, conversationId } = await params;
  const t = await getTranslations("customerChat");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/customer-chat/${workspaceId}/${conversationId}`;
  const res = await loadForPage<VisitorConversation>(
    `/tenants/${tenantId}/workspaces/${workspaceId}/visitor-conversations/${conversationId}`,
    here,
  );
  if (!res.ok) return <Alert tone="danger">{te("generic")}</Alert>;
  const c = res.data;
  const who = (author: string, name?: string | null) =>
    author === "visitor"
      ? (c.item.visitor_name ?? t("visitor"))
      : author === "agent"
        ? t("teamMember")
        : (name ?? t("formerMember"));

  return (
    <div className="flex max-w-3xl flex-col gap-6">
      <RefreshWhileActive active={c.item.status !== "solved"} every={8000} />
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/customer-chat`}
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("backToInbox")}
        </Link>
        <h1 className="text-xl font-semibold break-words">{c.item.visitor_name ?? t("visitor")}</h1>
        <p className="text-text-muted text-sm break-words">
          {t(`status.${c.item.status}`)}
          {" · "}
          {t(`channel.${c.item.channel}`)}
          {" · "}
          {c.item.widget_name}
          {c.item.visitor_contact ? ` · ${c.item.visitor_contact}` : ""}
          {c.page_url ? ` · ${c.page_url}` : ""}
        </p>
      </div>
      {c.item.status === "needs_person" ? <Alert tone="info">{t("needsPersonNote")}</Alert> : null}
      {c.item.taken_over_by_name ? (
        <Alert tone="info">{t("handledNote", { name: c.item.taken_over_by_name })}</Alert>
      ) : null}
      <ol className="flex flex-col gap-2" aria-label={t("messages")}>
        {c.messages.map((m) => (
          <li key={m.id}>
            <Card
              className={`flex flex-col gap-1 ${m.author === "visitor" ? "" : "bg-surface-muted"}`}
            >
              <span className="text-text-muted text-xs">
                {who(m.author, m.author_name)}
                {" · "}
                {format.dateTime(new Date(m.created_at), {
                  dateStyle: "medium",
                  timeStyle: "short",
                })}
              </span>
              <p className="text-sm break-words whitespace-pre-wrap">
                {m.error_code ? t("answerFailed") : m.body}
              </p>
              {m.delivery ? (
                <span
                  className={`text-xs ${m.delivery === "failed" ? "text-danger" : "text-text-muted"}`}
                >
                  {m.delivery === "failed"
                    ? m.delivery_error === "outside_window"
                      ? t("delivery.outside_window")
                      : t("delivery.failed")
                    : t(`delivery.${m.delivery}`)}
                </span>
              ) : null}
            </Card>
          </li>
        ))}
      </ol>
      {c.can_answer ? (
        <Card>
          <ConversationActions tenantId={tenantId} workspaceId={workspaceId} conversation={c} />
        </Card>
      ) : null}
    </div>
  );
}
