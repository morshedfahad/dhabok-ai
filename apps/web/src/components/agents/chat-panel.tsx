"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";

import { apiStream, type StreamEvent } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { ToolsUsed } from "@/components/tools/tools-used";
import {
  ListenButton,
  MicButton,
  speakNow,
  useReadAloud,
  useVoiceStatus,
} from "@/components/voice/voice";
import { webFieldCodes } from "@/lib/field-codes";
import type { ChatMessage, ChatSource } from "@/lib/types";

const MESSAGE_MAX = 8_000;
const REPLY_ERRORS = [
  "no_model",
  "rate_limited",
  "unavailable",
  "key_rejected",
  "deployment_not_found",
  "rejected",
  "bad_response",
  "empty_reply",
] as const;

type ReplyErrorKey = `replyError.${(typeof REPLY_ERRORS)[number] | "other"}`;

/** The message to show for a failed reply's code. */
export function replyErrorKey(code: string | null | undefined): ReplyErrorKey {
  const known = REPLY_ERRORS.find((c) => c === code);
  return known ? `replyError.${known}` : "replyError.other";
}

/**
 * One conversation: its messages and a box to write the next one. The reply
 * appears piece by piece as the agent writes it.
 */
export function ChatPanel({
  tenantId,
  path,
  chatPage,
  conversationId,
  initial,
}: {
  tenantId: string;
  /** API path of the agent. */
  path: string;
  /** Site path of the chat page. */
  chatPage: string;
  conversationId: string | null;
  initial: ChatMessage[];
}) {
  const t = useTranslations("chat");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [messages, setMessages] = useState<ChatMessage[]>(initial);
  const [draft, setDraft] = useState("");
  const [writing, setWriting] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [lost, setLost] = useState(false);
  const voice = useVoiceStatus(tenantId);
  const [readAloud, setReadAloud] = useReadAloud();
  const conversation = useRef(conversationId);
  const end = useRef<HTMLDivElement>(null);

  useEffect(() => {
    end.current?.scrollIntoView?.({ block: "end" });
  }, [messages, writing]);

  async function send(event?: FormEvent<HTMLFormElement>) {
    event?.preventDefault();
    if (busy || !draft.trim()) return;
    setBusy(true);
    setLost(false);
    let started = false;
    let finished = false;
    const onEvent = ({ event: name, data }: StreamEvent) => {
      const d = data as {
        conversation_id?: string;
        message?: ChatMessage;
        text?: string;
        code?: string;
      };
      if (name === "start" && d.message) {
        started = true;
        const message = d.message;
        setDraft("");
        setMessages((m) => [...m, message]);
        setWriting("");
        if (d.conversation_id && !conversation.current) {
          conversation.current = d.conversation_id;
          window.history.replaceState(null, "", `${chatPage}?c=${d.conversation_id}`);
        }
      } else if (name === "delta" && typeof d.text === "string") {
        const piece = d.text;
        setWriting((w) => (w ?? "") + piece);
      } else if ((name === "done" || name === "error") && d.message) {
        finished = true;
        const message = d.message;
        setWriting(null);
        setMessages((m) => [...m, message]);
        if (readAloud && voice?.speak && !message.error) void speakNow(tenantId, message.content);
      } else if (name === "error") {
        finished = true;
        setWriting(null);
        setLost(true);
      }
    };
    const res = await form.submit(() =>
      apiStream(path + "/chat", { conversation_id: conversation.current, message: draft }, onEvent),
    );
    if (started && (!res || !finished)) {
      // The reply is still stored on the server; reload shows it.
      setWriting(null);
      setLost(true);
    }
    setBusy(false);
    if (started) router.refresh();
  }

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void send();
    }
  }

  const fieldError = form.fieldError("message");

  return (
    <section aria-label={t("conversation")} className="flex min-w-0 flex-col gap-4">
      <div
        className="border-border rounded-ui flex min-h-64 flex-col gap-3 border p-3"
        aria-live="polite"
        aria-busy={busy}
      >
        {messages.length === 0 && writing === null ? (
          <p className="text-text-muted text-sm">{t("empty")}</p>
        ) : null}
        {messages.map((m) => (
          <Bubble key={m.id} role={m.role} label={m.role === "user" ? t("you") : t("agent")}>
            {m.error ? <span className="text-danger">{t(replyErrorKey(m.error))}</span> : m.content}
            {m.sources && m.sources.length > 0 ? <Sources sources={m.sources} /> : null}
            {m.role === "assistant" && !m.error ? (
              <span className="mt-1 block whitespace-normal">
                <ListenButton tenantId={tenantId} text={m.content} />
              </span>
            ) : null}
            <ToolsUsed tools={m.tools_used} />
          </Bubble>
        ))}
        {writing !== null ? (
          <Bubble role="assistant" label={t("agent")}>
            {writing || <span className="text-text-muted">{t("thinking")}</span>}
          </Bubble>
        ) : null}
        {lost ? (
          <p role="alert" className="text-danger text-sm">
            {t("lost")}
          </p>
        ) : null}
        <div ref={end} />
      </div>
      <form onSubmit={send} noValidate className="flex flex-col gap-2">
        <FormAlert message={fieldError ? null : form.message} error={form.error} />
        <label htmlFor="message" className="text-sm font-medium">
          {t("messageLabel")}
        </label>
        <textarea
          id="message"
          name="message"
          rows={3}
          maxLength={MESSAGE_MAX}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
          aria-invalid={fieldError ? true : undefined}
          aria-describedby={fieldError ? "message-error message-hint" : "message-hint"}
          className="border-border bg-surface rounded-ui focus-visible:ring-primary w-full border p-2 text-base focus-visible:ring-2 focus-visible:outline-none"
        />
        <p id="message-hint" className="text-text-muted text-sm">
          {t("messageHint")}
        </p>
        {fieldError ? (
          <p id="message-error" className="text-danger text-sm">
            {fieldError}
          </p>
        ) : null}
        <div className="flex flex-wrap items-center gap-3">
          <Button type="submit" disabled={busy || !draft.trim()}>
            {busy ? t("sending") : t("send")}
          </Button>
          <MicButton
            tenantId={tenantId}
            disabled={busy}
            onText={(text) => setDraft((d) => (d.trim() ? `${d.trimEnd()} ${text}` : text))}
          />
          {voice?.speak ? (
            <label className="inline-flex min-h-11 items-center gap-2 text-sm">
              <input
                type="checkbox"
                checked={readAloud}
                onChange={(e) => setReadAloud(e.target.checked)}
                className="size-4"
              />
              {t("readAloud")}
            </label>
          ) : null}
        </div>
      </form>
    </section>
  );
}

/** The passages a reply was given, numbered as the reply cites them. */
function Sources({ sources }: { sources: ChatSource[] }) {
  const t = useTranslations("chat");
  return (
    <details className="mt-2 text-sm whitespace-normal">
      <summary className="text-primary cursor-pointer">
        {t("sources", { count: sources.length })}
      </summary>
      <ol className="mt-2 flex flex-col gap-2">
        {sources.map((s) => (
          <li key={s.n} className="flex flex-col gap-0.5">
            <span className="font-medium break-words">
              [{s.n}] {s.document_name}
            </span>
            <span className="text-text-muted break-words">{s.excerpt}</span>
          </li>
        ))}
      </ol>
    </details>
  );
}

function Bubble({
  role,
  label,
  children,
}: {
  role: "user" | "assistant";
  label: string;
  children: React.ReactNode;
}) {
  return (
    <div className={role === "user" ? "flex justify-end" : "flex justify-start"}>
      <div
        className={`rounded-ui max-w-[85%] px-3 py-2 break-words whitespace-pre-wrap ${
          role === "user" ? "bg-primary text-primary-fg" : "bg-surface-muted"
        }`}
      >
        <span className="sr-only">{label}: </span>
        {children}
      </div>
    </div>
  );
}
