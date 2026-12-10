"use client";

import { Sparkles } from "lucide-react";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useId, useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { cn } from "@dhabok/ui/cn";
import { loose } from "@dhabok/ui/i18n-dynamic";
import { type ChatBox, canMessage, canPost, type SocialComment } from "@/lib/social";

import { useSocialError } from "./composer";

function useRun() {
  const router = useRouter();
  const explain = useSocialError();
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  async function run(
    key: string,
    method: "POST" | "PATCH" | "DELETE",
    path: string,
    body?: unknown,
  ) {
    setBusy(key);
    setError(null);
    const res = await apiCall(method, path, body);
    setBusy(null);
    if (res.ok) router.refresh();
    else setError(explain(res.error));
    return res;
  }
  return { busy, error, run };
}

/** Approve, decline, retry or cancel a post. */
export function PostActions({
  tenantId,
  postId,
  status,
  canPublish,
  isMine,
}: {
  tenantId: string;
  postId: string;
  status: string;
  canPublish: boolean;
  isMine: boolean;
}) {
  const t = loose(useTranslations("social.post"));
  const { busy, error, run } = useRun();
  const [asking, setAsking] = useState(false);
  const decide = (d: string) =>
    run(d, "POST", `/tenants/${tenantId}/social/posts/${postId}/decision`, { decision: d });
  const buttons: { key: string; variant: "primary" | "outline" | "ghost" }[] = [];
  if (canPublish && status === "pending")
    buttons.push({ key: "approve", variant: "primary" }, { key: "decline", variant: "outline" });
  if (canPublish && status === "failed") buttons.push({ key: "retry", variant: "primary" });
  if ((canPublish || isMine) && ["pending", "approved", "failed"].includes(status))
    buttons.push({ key: "cancel", variant: "ghost" });
  if (!buttons.length) return null;
  return (
    <div className="flex flex-col gap-1">
      <div className="flex flex-wrap gap-2">
        {buttons.map((b) =>
          b.key === "cancel" && !asking ? (
            <Button key={b.key} size="sm" variant="ghost" onClick={() => setAsking(true)}>
              {t("cancel")}
            </Button>
          ) : (
            <Button
              key={b.key}
              size="sm"
              variant={b.key === "cancel" ? "outline" : b.variant}
              disabled={busy !== null}
              onClick={() => void decide(b.key)}
            >
              {busy === b.key ? t("working") : b.key === "cancel" ? t("cancelSure") : t(b.key)}
            </Button>
          ),
        )}
      </div>
      {error ? (
        <p role="alert" className="text-danger text-sm">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** Answer a comment, with an AI suggestion; or approve a waiting reply. */
export function CommentReply({
  tenantId,
  comment,
  canPost,
  canPublish,
}: {
  tenantId: string;
  comment: SocialComment;
  canPost: boolean;
  canPublish: boolean;
}) {
  const t = useTranslations("social.comments");
  const id = useId();
  const explain = useSocialError();
  const { busy, error, run } = useRun();
  const [open, setOpen] = useState(false);
  const [text, setText] = useState(comment.reply_body ?? "");
  const [suggesting, setSuggesting] = useState(false);
  const [suggestError, setSuggestError] = useState<string | null>(null);

  async function suggest() {
    setSuggesting(true);
    setSuggestError(null);
    const res = await apiCall<{ text: string }>(
      "POST",
      `/tenants/${tenantId}/social/comments/${comment.id}/suggest`,
      {},
    );
    setSuggesting(false);
    if (res.ok) setText(res.data.text);
    else setSuggestError(explain(res.error));
  }

  if (comment.reply_status === "sent") return null;
  if (comment.reply_status === "pending" && canPublish) {
    return (
      <div className="flex flex-col gap-1">
        <div className="flex flex-wrap gap-2">
          <Button
            size="sm"
            disabled={busy !== null}
            onClick={() =>
              void run(
                "approve",
                "POST",
                `/tenants/${tenantId}/social/comments/${comment.id}/decision`,
                {
                  approve: true,
                },
              )
            }
          >
            {busy === "approve" ? t("sending") : t("approveReply")}
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={busy !== null}
            onClick={() =>
              void run(
                "decline",
                "POST",
                `/tenants/${tenantId}/social/comments/${comment.id}/decision`,
                {
                  approve: false,
                },
              )
            }
          >
            {t("declineReply")}
          </Button>
        </div>
        {error ? (
          <p role="alert" className="text-danger text-sm">
            {error}
          </p>
        ) : null}
      </div>
    );
  }
  if (!canPost || comment.reply_status === "pending") return null;
  if (!open) {
    return (
      <Button size="sm" variant="outline" className="self-start" onClick={() => setOpen(true)}>
        {comment.reply_status === "failed" ? t("tryAgain") : t("reply")}
      </Button>
    );
  }
  return (
    <form
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void run("send", "POST", `/tenants/${tenantId}/social/comments/${comment.id}/reply`, {
          body: text,
        }).then((res) => {
          if (res.ok) setOpen(false);
        });
      }}
      className="flex flex-col gap-2"
    >
      <label htmlFor={`${id}-reply`} className="sr-only">
        {t("replyTo", { name: comment.author || t("someone") })}
      </label>
      <textarea
        id={`${id}-reply`}
        value={text}
        onChange={(e) => setText(e.target.value)}
        rows={3}
        maxLength={2000}
        className="rounded-ui border-border bg-surface focus-visible:outline-primary w-full border px-3 py-2 text-base"
      />
      <div className="flex flex-wrap gap-2">
        <Button type="submit" size="sm" disabled={busy !== null || text.trim() === ""}>
          {busy === "send" ? t("sending") : canPublish ? t("send") : t("sendForApproval")}
        </Button>
        <Button size="sm" variant="outline" disabled={suggesting} onClick={() => void suggest()}>
          <Sparkles aria-hidden="true" className={cn("size-4", suggesting && "animate-pulse")} />
          {suggesting ? t("suggesting") : t("suggest")}
        </Button>
        <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
          {t("close")}
        </Button>
      </div>
      {error || suggestError ? (
        <p role="alert" className="text-danger text-sm">
          {error ?? suggestError}
        </p>
      ) : null}
    </form>
  );
}

/** Connect Facebook and Instagram through Meta. */
export function ConnectMeta({
  tenantId,
  again = false,
  provider = "meta",
}: {
  tenantId: string;
  again?: boolean;
  /** `meta` (Facebook, Instagram, WhatsApp), `linkedin`, `x`, `youtube` or `tiktok`. */
  provider?: "meta" | "linkedin" | "x" | "youtube" | "tiktok";
}) {
  const t = useTranslations("social.accounts");
  const explain = useSocialError();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const label =
    provider === "linkedin"
      ? t("connectLinkedin")
      : provider === "x"
        ? t("connectX")
        : provider === "youtube"
          ? t("connectYoutube")
          : provider === "tiktok"
            ? t("connectTiktok")
            : again
              ? t("reconnect")
              : t("connectMeta");
  async function go() {
    setBusy(true);
    setError(null);
    const res = await apiCall<{ url: string }>(
      "POST",
      `/tenants/${tenantId}/social/connect/${provider}`,
    );
    if (res.ok) {
      window.location.assign(res.data.url);
      return;
    }
    setBusy(false);
    setError(explain(res.error));
  }
  return (
    <div className="flex flex-col gap-1">
      <Button
        onClick={() => void go()}
        disabled={busy}
        variant={provider === "meta" ? "primary" : "outline"}
        className="self-start"
      >
        {busy ? t("opening") : label}
      </Button>
      {error ? (
        <p role="alert" className="text-danger text-sm">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** Switch automatic posting, choose who answers messages, or remove an account. */
export function AccountControls({
  tenantId,
  accountId,
  autoPost,
  platform,
  chatWidgetId,
  chatBoxes,
}: {
  tenantId: string;
  accountId: string;
  autoPost: boolean;
  platform: string;
  chatWidgetId: string | null;
  chatBoxes: ChatBox[];
}) {
  const t = useTranslations("social.accounts");
  const { busy, error, run } = useRun();
  const [asking, setAsking] = useState(false);
  const path = `/tenants/${tenantId}/social/accounts/${accountId}`;
  const selectId = `answer-${accountId}`;
  return (
    <div className="flex flex-col gap-2">
      {canMessage(platform) ? (
        <div className="flex flex-col gap-1">
          <label htmlFor={selectId} className="text-sm font-medium">
            {t("answeredBy")}
          </label>
          <select
            id={selectId}
            value={chatWidgetId ?? ""}
            disabled={busy !== null || chatBoxes.length === 0}
            onChange={(e) =>
              void run("answer", "PATCH", path, { chat_widget_id: e.target.value || null })
            }
            className="border-border bg-surface rounded-ui min-h-11 border px-3 text-sm"
          >
            <option value="">{t("answeredByNone")}</option>
            {chatBoxes.map((b) => (
              <option key={b.id} value={b.id}>
                {b.name}
              </option>
            ))}
          </select>
          <span className="text-text-muted text-xs">
            {chatBoxes.length === 0 ? t("answeredByNeedBox") : t("answeredByHint")}
          </span>
        </div>
      ) : null}
      {canPost(platform) ? (
        <label className="flex min-h-11 cursor-pointer items-center gap-3 text-sm">
          <input
            type="checkbox"
            role="switch"
            checked={autoPost}
            disabled={busy !== null}
            onChange={(e) => void run("auto", "PATCH", path, { auto_post: e.target.checked })}
            className="accent-primary size-5"
          />
          <span>
            <span className="font-medium">{t("autoPost")}</span>
            <span className="text-text-muted block text-xs">
              {autoPost ? t("autoPostOn") : t("autoPostOff")}
            </span>
          </span>
        </label>
      ) : null}
      <div className="flex flex-wrap gap-2">
        {asking ? (
          <>
            <Button
              size="sm"
              variant="outline"
              disabled={busy !== null}
              onClick={() => void run("remove", "DELETE", path)}
            >
              {t("removeSure")}
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setAsking(false)}>
              {t("keep")}
            </Button>
          </>
        ) : (
          <Button size="sm" variant="ghost" onClick={() => setAsking(true)}>
            {t("remove")}
          </Button>
        )}
      </div>
      {error ? (
        <p role="alert" className="text-danger text-sm">
          {error}
        </p>
      ) : null}
    </div>
  );
}
