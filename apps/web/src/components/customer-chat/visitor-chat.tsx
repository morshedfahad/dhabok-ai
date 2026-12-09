"use client";

import { useTranslations } from "next-intl";
import { type FormEvent, useCallback, useEffect, useRef, useState } from "react";

import { Button } from "@dhabok/ui/button";
import type { VisitorSession, VisitorThread } from "@/lib/types";

const POLL_MS = 5000;

/** Where this browser keeps its conversation with one chat box. */
export function storageKey(widgetKey: string): string {
  return `dhabok-chat:${widgetKey}`;
}

/** A stored session, if it looks like one. */
export function readSession(raw: string | null): VisitorSession | null {
  if (!raw) return null;
  try {
    const v = JSON.parse(raw) as Partial<VisitorSession>;
    return typeof v.conversation_id === "string" &&
      /^[0-9a-f-]{36}$/.test(v.conversation_id) &&
      typeof v.token === "string" &&
      /^[A-Za-z0-9_-]{43}$/.test(v.token)
      ? { conversation_id: v.conversation_id, token: v.token }
      : null;
  } catch {
    return null;
  }
}

async function call<T>(
  method: "GET" | "POST",
  path: string,
  token: string | null,
  body?: unknown,
): Promise<{ ok: boolean; status: number; data?: T; reason?: string }> {
  const headers: Record<string, string> = { accept: "application/json" };
  if (body !== undefined) headers["content-type"] = "application/json";
  if (token) headers["x-visitor-token"] = token;
  try {
    const res = await fetch(`/api/v1${path}`, {
      method,
      headers,
      credentials: "omit",
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });
    const json = (await res.json().catch(() => null)) as
      (T & { error?: { details?: { reason?: string } } }) | null;
    return {
      ok: res.ok,
      status: res.status,
      ...(res.ok && json ? { data: json } : {}),
      ...(json?.error?.details?.reason ? { reason: json.error.details.reason } : {}),
    };
  } catch {
    return { ok: false, status: 0 };
  }
}

/** The visitor's side of a business's chat box. */
export function VisitorChat({
  widgetKey,
  name,
  greeting,
  pageUrl,
}: {
  widgetKey: string;
  name: string;
  greeting: string;
  pageUrl: string;
}) {
  const t = useTranslations("visitorChat");
  const [session, setSession] = useState<VisitorSession | null>(() => {
    if (typeof window === "undefined") return null;
    try {
      return readSession(localStorage.getItem(storageKey(widgetKey)));
    } catch {
      return null;
    }
  });
  const [thread, setThread] = useState<VisitorThread | null>(null);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const end = useRef<HTMLDivElement>(null);
  const base = `/public/chat/${widgetKey}/conversations`;

  const refresh = useCallback(
    async (s: VisitorSession) => {
      const res = await call<VisitorThread>("GET", `${base}/${s.conversation_id}`, s.token);
      if (res.ok && res.data) setThread(res.data);
      else if (res.status === 404) {
        // The conversation is gone (or the chat box was changed): start again.
        try {
          localStorage.removeItem(storageKey(widgetKey));
        } catch {}
        setSession(null);
        setThread(null);
      }
    },
    [base, widgetKey],
  );

  // A conversation from an earlier visit: load it once.
  const loaded = useRef(false);
  useEffect(() => {
    if (loaded.current || !session) return;
    loaded.current = true;
    void refresh(session);
  }, [refresh, session]);

  const waiting = thread?.status === "needs_person" || thread?.with_person === true;
  useEffect(() => {
    if (!session || !waiting) return;
    const id = window.setInterval(() => void refresh(session), POLL_MS);
    return () => window.clearInterval(id);
  }, [session, waiting, refresh]);

  useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, [thread?.messages.length, busy]);

  async function ensureSession(): Promise<VisitorSession | null> {
    if (session) return session;
    const res = await call<VisitorSession>("POST", base, null, { page_url: pageUrl || null });
    if (!res.ok || !res.data) {
      setProblem(res.status === 429 ? t("tooMany") : t("failed"));
      return null;
    }
    try {
      localStorage.setItem(storageKey(widgetKey), JSON.stringify(res.data));
    } catch {}
    setSession(res.data);
    return res.data;
  }

  async function send(body: string, askPerson: boolean) {
    setBusy(true);
    setProblem(null);
    const s = await ensureSession();
    if (!s) {
      setBusy(false);
      return;
    }
    const res = await call<VisitorThread>(
      "POST",
      `${base}/${s.conversation_id}/messages`,
      s.token,
      {
        body,
        ask_person: askPerson,
      },
    );
    if (res.ok && res.data) {
      setThread(res.data);
      setText("");
    } else if (res.status === 429) setProblem(t("tooMany"));
    else if (res.status === 409 || res.status === 402) {
      setProblem(t("busy"));
      setText("");
      void refresh(s);
    } else if (res.status === 422) setProblem(t("tooLong"));
    else setProblem(t("failed"));
    setBusy(false);
  }

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (text.trim() === "" || busy) return;
    void send(text, false);
  }

  return (
    <main className="bg-bg text-text flex h-dvh flex-col">
      <header className="bg-primary text-primary-fg px-4 py-3">
        <h1 className="font-semibold break-words">{name}</h1>
        <p className="text-sm opacity-90">
          {thread?.with_person ? t("withPerson") : waiting ? t("waitingPerson") : t("aiNote")}
        </p>
      </header>
      <div className="flex-1 overflow-y-auto px-4 py-3" aria-live="polite">
        <ol className="flex flex-col gap-2">
          {greeting ? (
            <li className="bg-surface rounded-ui border-border max-w-[85%] border p-3 text-sm break-words whitespace-pre-wrap">
              {greeting}
            </li>
          ) : null}
          {thread?.messages.map((m) => (
            <li
              key={m.id}
              className={
                m.author === "visitor"
                  ? "bg-primary text-primary-fg rounded-ui ms-auto max-w-[85%] p-3 text-sm break-words whitespace-pre-wrap"
                  : "bg-surface rounded-ui border-border max-w-[85%] border p-3 text-sm break-words whitespace-pre-wrap"
              }
            >
              {m.author === "person" ? (
                <span className="text-text-muted mb-1 block text-xs">{t("team")}</span>
              ) : null}
              {m.error_code ? t("answerFailed") : m.body}
            </li>
          ))}
          {busy ? (
            <li className="text-text-muted text-sm" role="status">
              {t("typing")}
            </li>
          ) : null}
        </ol>
        <div ref={end} />
      </div>
      {problem ? (
        <p className="text-danger px-4 pb-1 text-sm" role="alert">
          {problem}
        </p>
      ) : null}
      <form onSubmit={onSubmit} className="border-border flex flex-col gap-2 border-t p-3">
        <label htmlFor="visitor-message" className="sr-only">
          {t("message")}
        </label>
        <div className="flex gap-2">
          <textarea
            id="visitor-message"
            rows={2}
            maxLength={4000}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                e.currentTarget.form?.requestSubmit();
              }
            }}
            placeholder={t("placeholder")}
            className="border-border bg-surface rounded-ui focus-visible:outline-focus min-h-11 flex-1 resize-none border px-3 py-2 text-sm"
          />
          <Button type="submit" disabled={busy || text.trim() === ""}>
            {t("send")}
          </Button>
        </div>
        {!waiting ? (
          <button
            type="button"
            onClick={() => void send("", true)}
            disabled={busy}
            className="text-primary self-start text-sm underline underline-offset-4"
          >
            {t("askPerson")}
          </button>
        ) : null}
      </form>
    </main>
  );
}
