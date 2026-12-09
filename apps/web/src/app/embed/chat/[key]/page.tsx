import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { VisitorChat } from "@/components/customer-chat/visitor-chat";
import { apiGet } from "@/lib/server-api";
import type { PublicWidget } from "@/lib/types";

export const dynamic = "force-dynamic";

type Params = Promise<{ key: string }>;
type Search = Promise<{ page?: string }>;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("visitorChat");
  return { title: t("title"), robots: { index: false, follow: false } };
}

/** A business's chat box, shown in a frame on its website. */
export default async function EmbedChatPage({
  params,
  searchParams,
}: {
  params: Params;
  searchParams: Search;
}) {
  const { key } = await params;
  const { page } = await searchParams;
  const t = await getTranslations("visitorChat");
  const res = /^[A-Za-z0-9_-]{20,64}$/.test(key)
    ? await apiGet<PublicWidget>(`/public/chat/${key}`)
    : null;
  if (!res?.ok) {
    return (
      <main className="bg-bg text-text flex h-dvh items-center justify-center p-6 text-center">
        <p className="text-text-muted text-sm">{t("unavailable")}</p>
      </main>
    );
  }
  return (
    <VisitorChat
      widgetKey={key}
      name={res.data.name}
      greeting={res.data.greeting}
      pageUrl={typeof page === "string" ? page.slice(0, 500) : ""}
    />
  );
}
