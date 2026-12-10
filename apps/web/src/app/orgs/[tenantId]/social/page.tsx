import { ExternalLink, Heart, MessageCircle, Repeat2 } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { cn } from "@dhabok/ui/cn";
import { loose } from "@dhabok/ui/i18n-dynamic";
import { Composer } from "@/components/social/composer";
import { PlatformIcon } from "@/components/social/platform-icon";
import {
  AccountControls,
  CommentReply,
  ConnectMeta,
  PostActions,
} from "@/components/social/social-actions";
import { apiGet, getSession } from "@/lib/server-api";
import {
  isOpen,
  pickTab,
  TABS,
  type SocialComment,
  type SocialPageData,
  type SocialPost,
} from "@/lib/social";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("social");
  return { title: t("title") };
}

function one(v: string | string[] | undefined): string {
  return Array.isArray(v) ? (v[0] ?? "") : (v ?? "");
}

const STATUS_TONE: Record<string, string> = {
  pending: "bg-[#FBF8BE] text-[#14171F]",
  approved: "bg-surface-muted text-text",
  publishing: "bg-surface-muted text-text",
  published: "bg-success-bg text-success",
  failed: "bg-danger-bg text-danger",
  declined: "bg-surface-muted text-text-muted",
  cancelled: "bg-surface-muted text-text-muted",
};

export default async function SocialPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const { tenantId } = await params;
  const query = await searchParams;
  const t = loose(await getTranslations("social"));
  const format = await getFormatter();
  const base = `/orgs/${tenantId}/social`;
  const [page, session] = await Promise.all([
    apiGet<SocialPageData>(`/tenants/${tenantId}/social`),
    getSession(),
  ]);

  const header = (
    <div className="flex flex-col gap-2">
      <h1 className="text-xl font-semibold">{t("title")}</h1>
      <p className="text-text-muted max-w-prose">{t("intro")}</p>
    </div>
  );
  if (!page.ok) {
    return (
      <div className="flex flex-col gap-6">
        {header}
        <Alert tone={page.error.code === "module_not_enabled" ? "info" : "danger"}>
          {page.error.code === "module_not_enabled"
            ? t("notEnabled")
            : page.error.code === "forbidden"
              ? t("notAllowed")
              : t("unavailable")}
        </Alert>
      </div>
    );
  }
  const data = page.data;
  const { rights } = data;
  const me = session?.user.id ?? "";
  const tab = data.accounts.length === 0 ? "accounts" : pickTab(one(query.tab));
  const meta = one(query.meta);

  const [posts, comments] = await Promise.all([
    tab === "posts" || tab === "approvals"
      ? apiGet<{ posts: SocialPost[] }>(
          `/tenants/${tenantId}/social/posts${tab === "approvals" ? "?filter=pending" : ""}`,
        )
      : null,
    tab === "comments"
      ? apiGet<{ comments: SocialComment[] }>(`/tenants/${tenantId}/social/comments`)
      : null,
  ]);

  const count = (k: string) =>
    k === "approvals" ? data.waiting_posts : k === "comments" ? data.waiting_replies : 0;

  const when = (iso: string | null) =>
    iso ? format.dateTime(new Date(iso), { dateStyle: "medium", timeStyle: "short" }) : null;

  return (
    <div className="flex flex-col gap-6">
      {header}

      {meta ? (
        <Alert tone={meta === "connected" ? "success" : meta === "denied" ? "info" : "danger"}>
          {t(`meta.${["connected", "none", "denied"].includes(meta) ? meta : "failed"}`)}
        </Alert>
      ) : null}
      {(["linkedin", "x", "youtube", "tiktok"] as const).map((p) => {
        const outcome = one(query[p]);
        if (!outcome) return null;
        const known = ["connected", "denied", "none"].includes(outcome) ? outcome : "failed";
        return (
          <Alert
            key={p}
            tone={
              known === "connected"
                ? "success"
                : known === "denied" || known === "none"
                  ? "info"
                  : "danger"
            }
          >
            {t(`connectResult.${known}`, { platform: t(`accounts.platform.${p}`) })}
          </Alert>
        );
      })}
      {data.accounts.some((a) => a.status === "reconnect") ? (
        <Alert tone="danger">{t("reconnectNeeded")}</Alert>
      ) : null}

      <nav aria-label={t("sections")} className="-mx-4 overflow-x-auto px-4 md:mx-0 md:px-0">
        <ul className="bg-surface-muted rounded-ui flex w-max gap-1 p-1">
          {TABS.map((k) => (
            <li key={k}>
              <Link
                href={`${base}?tab=${k}`}
                aria-current={tab === k ? "page" : undefined}
                className={cn(
                  "rounded-ui text-text-muted hover:text-text flex h-10 items-center gap-2 px-4 text-sm font-medium whitespace-nowrap transition-colors",
                  tab === k && "bg-surface text-text shadow-sm",
                )}
              >
                {t(`tabs.${k}`)}
                {count(k) > 0 ? (
                  <span className="bg-primary text-primary-fg grid h-5 min-w-5 place-items-center rounded-full px-1 text-xs">
                    {count(k)}
                  </span>
                ) : null}
              </Link>
            </li>
          ))}
        </ul>
      </nav>

      {tab === "posts" && rights.post && data.accounts.length > 0 ? (
        <Card>
          <h2 className="mb-4 text-lg font-semibold">{t("composer.title")}</h2>
          <Composer
            tenantId={tenantId}
            accounts={data.accounts}
            writingModels={data.writing_models}
            pictureModels={data.picture_models}
          />
        </Card>
      ) : null}

      {posts ? (
        posts.ok ? (
          posts.data.posts.length === 0 ? (
            <p className="text-text-muted">
              {tab === "approvals" ? t("emptyApprovals") : t("emptyPosts")}
            </p>
          ) : (
            <ul className="grid gap-4 md:grid-cols-2">
              {posts.data.posts.map((p) => (
                <li
                  key={p.id}
                  className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-4 transition-shadow hover:shadow-md"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="flex min-w-0 items-center gap-2 text-sm font-medium">
                      <PlatformIcon platform={p.platform} />
                      <span className="truncate">{p.account_name}</span>
                    </span>
                    <span
                      className={cn(
                        "shrink-0 rounded-full px-2.5 py-0.5 text-xs font-medium",
                        STATUS_TONE[p.status],
                      )}
                    >
                      {t(`status.${p.status}`)}
                    </span>
                  </div>
                  {p.media_id && p.media_type === "video/mp4" ? (
                    <video
                      src={`/api/v1/tenants/${tenantId}/social/media/${p.media_id}`}
                      controls
                      preload="metadata"
                      aria-label={t("post.videoAlt")}
                      className="rounded-ui bg-surface-muted max-h-64 w-full"
                    />
                  ) : p.media_id ? (
                    // eslint-disable-next-line @next/next/no-img-element -- private picture through the same-origin API
                    <img
                      src={`/api/v1/tenants/${tenantId}/social/media/${p.media_id}`}
                      alt={t("post.pictureAlt")}
                      loading="lazy"
                      className="rounded-ui bg-surface-muted max-h-64 w-full object-cover"
                    />
                  ) : null}
                  <p className="line-clamp-6 text-sm whitespace-pre-line">{p.body}</p>
                  <p className="text-text-muted text-xs">
                    {p.status === "published"
                      ? t("post.publishedAt", { when: when(p.published_at) ?? "" })
                      : p.scheduled_at
                        ? t("post.scheduledFor", { when: when(p.scheduled_at) ?? "" })
                        : t("post.createdBy", {
                            name: p.created_by_name ?? t("post.someone"),
                            when: when(p.created_at) ?? "",
                          })}
                    {p.source !== "person" ? ` · ${t(`post.source.${p.source}`)}` : ""}
                  </p>
                  {p.status === "failed" && p.error_code ? (
                    <p className="text-danger text-sm">
                      {t(
                        `post.errors.${["reconnect", "permission", "rate_limited", "needs_picture", "video_required", "needs_jpeg", "site_not_verified", "app_off"].includes(p.error_code) ? p.error_code : "other"}`,
                      )}
                    </p>
                  ) : null}
                  {p.status === "published" ? (
                    <div className="text-text-muted flex flex-wrap items-center gap-4 text-sm">
                      <span className="flex items-center gap-1">
                        <Heart aria-hidden="true" className="size-4" />
                        <span className="sr-only">{t("post.likes")}</span>
                        {format.number(p.likes)}
                      </span>
                      <span className="flex items-center gap-1">
                        <MessageCircle aria-hidden="true" className="size-4" />
                        <span className="sr-only">{t("post.comments")}</span>
                        {format.number(p.comments)}
                      </span>
                      <span className="flex items-center gap-1">
                        <Repeat2 aria-hidden="true" className="size-4" />
                        <span className="sr-only">{t("post.shares")}</span>
                        {format.number(p.shares)}
                      </span>
                      {p.external_url ? (
                        <a
                          href={p.external_url}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="text-primary ml-auto flex items-center gap-1 underline-offset-4 hover:underline"
                        >
                          {t("post.open")}
                          <ExternalLink aria-hidden="true" className="size-3.5" />
                        </a>
                      ) : null}
                    </div>
                  ) : null}
                  {isOpen(p.status) ? (
                    <PostActions
                      tenantId={tenantId}
                      postId={p.id}
                      status={p.status}
                      canPublish={rights.publish}
                      isMine={p.created_by === me}
                    />
                  ) : null}
                </li>
              ))}
            </ul>
          )
        ) : (
          <Alert tone="danger">{t("unavailable")}</Alert>
        )
      ) : null}

      {comments ? (
        comments.ok ? (
          comments.data.comments.length === 0 ? (
            <p className="text-text-muted">{t("comments.empty")}</p>
          ) : (
            <ul className="flex flex-col gap-3">
              {comments.data.comments.map((c) => (
                <li
                  key={c.id}
                  className="rounded-ui border-border bg-surface flex flex-col gap-2 border p-4"
                >
                  <p className="text-text-muted flex items-center gap-2 text-xs">
                    <PlatformIcon platform={c.platform} className="size-4" />
                    <span className="truncate">
                      {c.account_name} · “{c.post_excerpt}”
                    </span>
                  </p>
                  <p className="text-sm">
                    <span className="font-semibold">{c.author || t("comments.someone")}</span>{" "}
                    {c.body}
                  </p>
                  {c.reply_body && c.reply_status !== "none" ? (
                    <div className="border-primary bg-surface-muted rounded-ui border-l-4 px-3 py-2 text-sm">
                      <p className="text-text-muted mb-1 text-xs">
                        {t(`comments.replyStatus.${c.reply_status}`)}
                      </p>
                      {c.reply_body}
                    </div>
                  ) : null}
                  <CommentReply
                    tenantId={tenantId}
                    comment={c}
                    canPost={rights.post}
                    canPublish={rights.publish}
                  />
                </li>
              ))}
            </ul>
          )
        ) : (
          <Alert tone="danger">{t("unavailable")}</Alert>
        )
      ) : null}

      {tab === "accounts" ? (
        <div className="flex flex-col gap-4">
          {data.accounts.length === 0 ? (
            <Card>
              <h2 className="text-lg font-semibold">{t("accounts.startTitle")}</h2>
              <p className="text-text-muted mt-2 max-w-prose">{t("accounts.startBody")}</p>
            </Card>
          ) : (
            <ul className="grid gap-4 md:grid-cols-2">
              {data.accounts.map((a) => (
                <li
                  key={a.id}
                  className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-4"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="flex min-w-0 items-center gap-2 font-medium">
                      <PlatformIcon platform={a.platform} className="size-6 text-xs" />
                      <span className="truncate">{a.name}</span>
                    </span>
                    <span
                      className={cn(
                        "shrink-0 rounded-full px-2.5 py-0.5 text-xs font-medium",
                        a.status === "ok"
                          ? "bg-success-bg text-success"
                          : "bg-danger-bg text-danger",
                      )}
                    >
                      {t(`accounts.status.${a.status}`)}
                    </span>
                  </div>
                  <p className="text-text-muted text-xs">
                    {t(`accounts.platform.${a.platform}`)}
                    {a.connected_by_name
                      ? ` · ${t("accounts.connectedBy", { name: a.connected_by_name })}`
                      : ""}
                  </p>
                  {rights.publish ? (
                    <AccountControls
                      tenantId={tenantId}
                      accountId={a.id}
                      autoPost={a.auto_post}
                      platform={a.platform}
                      chatWidgetId={a.chat_widget_id}
                      chatBoxes={data.chat_boxes}
                    />
                  ) : null}
                </li>
              ))}
            </ul>
          )}
          {rights.publish ? (
            data.meta_available ||
            data.linkedin_available ||
            data.x_available ||
            data.youtube_available ||
            data.tiktok_available ? (
              <div className="flex flex-wrap gap-2">
                {data.meta_available ? (
                  <ConnectMeta
                    tenantId={tenantId}
                    again={data.accounts.some((a) => a.platform === "facebook")}
                  />
                ) : null}
                {data.linkedin_available ? (
                  <ConnectMeta tenantId={tenantId} provider="linkedin" />
                ) : null}
                {data.x_available ? <ConnectMeta tenantId={tenantId} provider="x" /> : null}
                {data.youtube_available ? (
                  <ConnectMeta tenantId={tenantId} provider="youtube" />
                ) : null}
                {data.tiktok_available ? (
                  <ConnectMeta tenantId={tenantId} provider="tiktok" />
                ) : null}
              </div>
            ) : (
              <Alert tone="info">{t("accounts.metaNotReady")}</Alert>
            )
          ) : data.accounts.length === 0 ? (
            <Alert tone="info">{t("accounts.askOwner")}</Alert>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
