import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { ChatPanel } from "@/components/agents/chat-panel";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { AgentView, ConversationDetail, ConversationView } from "@/lib/types";

export const dynamic = "force-dynamic";

type Params = Promise<{ tenantId: string; workspaceId: string; agentId: string }>;
type Search = Promise<{ c?: string | string[] }>;

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export async function generateMetadata({ params }: { params: Params }): Promise<Metadata> {
  const { tenantId, workspaceId, agentId } = await params;
  const res = await apiGet<AgentView>(
    `/tenants/${tenantId}/workspaces/${workspaceId}/agents/${agentId}`,
  );
  const t = await getTranslations("chat");
  return { title: res.ok ? t("pageTitle", { name: res.data.name }) : t("title") };
}

export default async function ChatPage({
  params,
  searchParams,
}: {
  params: Params;
  searchParams: Search;
}) {
  const { tenantId, workspaceId, agentId } = await params;
  const { c } = await searchParams;
  const conversationId = typeof c === "string" && UUID.test(c) ? c : null;
  const t = await getTranslations("chat");
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/agents/${agentId}`;
  const agentPage = `/orgs/${tenantId}/agents/${workspaceId}/${agentId}`;
  const here = `${agentPage}/chat${conversationId ? `?c=${conversationId}` : ""}`;
  const agent = await loadForPage<AgentView>(base, here);
  if (!agent.ok) return <Alert tone="danger">{t("unavailable")}</Alert>;
  const a = agent.data;
  if (!a.can_chat) {
    return (
      <div className="flex flex-col gap-4">
        <h1 className="text-xl font-semibold break-words">{a.name}</h1>
        <Alert tone="info">{t("notAllowed")}</Alert>
      </div>
    );
  }
  const [list, open] = await Promise.all([
    apiGet<ConversationView[]>(`${base}/conversations`),
    conversationId
      ? loadForPage<ConversationDetail>(`${base}/conversations/${conversationId}`, here)
      : Promise.resolve(null),
  ]);
  const conversations = list.ok ? list.data : [];

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-2">
        <Link href={agentPage} className="text-primary text-sm underline-offset-4 hover:underline">
          {t("back", { name: a.name })}
        </Link>
        <h1 className="text-xl font-semibold break-words">{t("pageTitle", { name: a.name })}</h1>
        {a.description ? <p className="text-text-muted break-words">{a.description}</p> : null}
      </div>
      {a.model_unavailable ? <Alert tone="info">{t("modelOff")}</Alert> : null}
      <div className="grid gap-4 lg:grid-cols-[16rem_1fr]">
        <nav aria-labelledby="conversations-title" className="flex flex-col gap-2">
          <h2 id="conversations-title" className="text-sm font-semibold">
            {t("conversations")}
          </h2>
          <Link
            href={`${agentPage}/chat`}
            className="text-primary text-sm underline-offset-4 hover:underline"
            aria-current={conversationId ? undefined : "page"}
          >
            {t("newConversation")}
          </Link>
          {!list.ok ? (
            <p className="text-danger text-sm">{t("unavailable")}</p>
          ) : conversations.length === 0 ? (
            <p className="text-text-muted text-sm">{t("noConversations")}</p>
          ) : (
            <ul className="flex flex-col gap-1">
              {conversations.map((cv) => (
                <li key={cv.id}>
                  <Link
                    href={`${agentPage}/chat?c=${cv.id}`}
                    aria-current={cv.id === conversationId ? "page" : undefined}
                    className="rounded-ui hover:bg-surface-muted aria-[current=page]:bg-surface-muted block truncate px-2 py-1 text-sm"
                  >
                    {cv.title}
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </nav>
        {open && !open.ok ? (
          <Alert tone="danger">{t("unavailable")}</Alert>
        ) : (
          <ChatPanel
            tenantId={tenantId}
            key={conversationId ?? "new"}
            path={base}
            chatPage={`${agentPage}/chat`}
            conversationId={conversationId}
            initial={open?.ok ? open.data.messages : []}
          />
        )}
      </div>
    </div>
  );
}
