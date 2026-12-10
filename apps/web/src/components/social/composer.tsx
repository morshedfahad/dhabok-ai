"use client";

import { CalendarClock, ImagePlus, Send, Sparkles, Wand2, X } from "lucide-react";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useId, useRef, useState } from "react";

import { apiCall, apiUpload } from "@dhabok/ui/api-client";
import type { ApiError } from "@dhabok/ui/types";
import { Button } from "@dhabok/ui/button";
import { cn } from "@dhabok/ui/cn";
import { loose } from "@dhabok/ui/i18n-dynamic";
import {
  knownError,
  knownReason,
  localToIso,
  minLocal,
  canPost,
  mediaProblem,
  takesVideo,
  needsPicture,
  textLimit,
  type ModelChoice,
  type SocialAccount,
  type SocialPost,
} from "@/lib/social";

import { PlatformIcon } from "./platform-icon";

const input =
  "rounded-ui border-border bg-surface focus-visible:outline-primary min-h-11 w-full border px-3 text-base";

/** The words for an API error on this page. */
export function useSocialError() {
  const t = loose(useTranslations("social"));
  return (error: ApiError | null): string | null => {
    if (!error) return null;
    const field = knownError(error.details);
    if (field) return t(`errors.${field}`);
    const reason = knownReason(error.details);
    if (reason) return t(`errors.${reason}`);
    if (error.code === "insufficient_credits") return t("errors.credits");
    if (error.code === "rate_limited") return t("errors.slowDown");
    if (error.code === "service_unavailable") return t("errors.aiDown");
    if (error.code === "forbidden") return t("errors.notAllowed");
    return t("errors.generic");
  };
}

/** Write a post to one or more accounts, with AI help and a picture. */
export function Composer({
  tenantId,
  accounts,
  writingModels,
  pictureModels,
}: {
  tenantId: string;
  accounts: SocialAccount[];
  writingModels: ModelChoice[];
  pictureModels: ModelChoice[];
}) {
  const t = useTranslations("social");
  const router = useRouter();
  const explain = useSocialError();
  const id = useId();
  const fileRef = useRef<HTMLInputElement>(null);
  const usable = accounts.filter((a) => a.status === "ok" && canPost(a.platform));
  const [chosen, setChosen] = useState<string[]>(usable.slice(0, 1).map((a) => a.id));
  const [body, setBody] = useState("");
  const [mediaId, setMediaId] = useState<string | null>(null);
  const [mediaKind, setMediaKind] = useState<string | null>(null);
  const [when, setWhen] = useState<"now" | "later">("now");
  const [at, setAt] = useState("");
  const [busy, setBusy] = useState<null | "write" | "draw" | "upload" | "post">(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [helper, setHelper] = useState<null | "write" | "draw">(null);
  const [brief, setBrief] = useState("");
  const [tone, setTone] = useState("friendly");
  const [language, setLanguage] = useState("");
  const [drawing, setDrawing] = useState("");
  const [shape, setShape] = useState("square");

  const platforms = usable.filter((a) => chosen.includes(a.id)).map((a) => a.platform);
  const limit = textLimit(platforms);
  const count = [...body].length;
  const pictureNeeded = needsPicture(platforms) && !mediaId;
  const problem = mediaProblem(platforms, mediaId ? mediaKind : null);
  const videoOk = usable.some((a) => takesVideo(a.platform));
  const isVideo = mediaKind?.startsWith("video/") ?? false;
  const approval = usable.some((a) => chosen.includes(a.id) && !a.auto_post);

  function toggle(accountId: string) {
    setChosen((c) =>
      c.includes(accountId) ? c.filter((x) => x !== accountId) : [...c, accountId],
    );
  }

  async function write() {
    setBusy("write");
    setError(null);
    const res = await apiCall<{ text: string }>("POST", `/tenants/${tenantId}/social/write`, {
      brief,
      platforms,
      tone,
      language: language || null,
      model_id: writingModels[0]?.id ?? null,
    });
    setBusy(null);
    if (res.ok) {
      setBody(res.data.text);
      setHelper(null);
    } else setError(explain(res.error));
  }

  async function draw() {
    setBusy("draw");
    setError(null);
    const res = await apiCall<{ id: string }>("POST", `/tenants/${tenantId}/social/picture`, {
      description: drawing,
      shape,
      model_id: pictureModels[0]?.id ?? null,
    });
    setBusy(null);
    if (res.ok) {
      setMediaId(res.data.id);
      setMediaKind("image/png");
      setHelper(null);
    } else setError(explain(res.error));
  }

  async function upload(file: File | undefined) {
    if (!file) return;
    setBusy("upload");
    setError(null);
    const res = await apiUpload<{ id: string }>("POST", `/tenants/${tenantId}/social/media`, file);
    setBusy(null);
    if (fileRef.current) fileRef.current.value = "";
    if (res.ok) {
      setMediaId(res.data.id);
      setMediaKind(file.type || "image/jpeg");
    } else setError(explain(res.error));
  }

  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    setBusy("post");
    setError(null);
    setDone(null);
    const res = await apiCall<{ posts: SocialPost[] }>(
      "POST",
      `/tenants/${tenantId}/social/posts`,
      {
        account_ids: chosen,
        body,
        media_id: mediaId,
        scheduled_at: when === "later" ? localToIso(at) : null,
        source: "person",
      },
    );
    setBusy(null);
    if (!res.ok) {
      setError(explain(res.error));
      return;
    }
    const waiting = res.data.posts.some((p) => p.status === "pending");
    setDone(waiting ? t("composer.sentForApproval") : t("composer.scheduled"));
    setBody("");
    setMediaId(null);
    setAt("");
    setWhen("now");
    router.refresh();
  }

  if (usable.length === 0) return null;

  return (
    <form onSubmit={submit} noValidate className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-2 text-sm font-medium">{t("composer.where")}</legend>
        <div className="flex flex-wrap gap-2">
          {usable.map((a) => {
            const on = chosen.includes(a.id);
            return (
              <label
                key={a.id}
                className={cn(
                  "rounded-ui border-border flex min-h-11 cursor-pointer items-center gap-2 border px-3 text-sm transition-[background-color,border-color,transform] active:scale-95",
                  on ? "border-primary bg-surface-muted font-medium" : "hover:bg-surface-muted",
                )}
              >
                <input
                  type="checkbox"
                  checked={on}
                  onChange={() => toggle(a.id)}
                  className="accent-primary size-4"
                />
                <PlatformIcon platform={a.platform} className="size-4" />
                <span className="max-w-48 truncate">{a.name}</span>
              </label>
            );
          })}
        </div>
      </fieldset>

      <div className="flex flex-col gap-2">
        <div className="flex flex-wrap items-end justify-between gap-2">
          <label htmlFor={`${id}-body`} className="text-sm font-medium">
            {t("composer.text")}
          </label>
          <div className="flex flex-wrap gap-2">
            <Button
              variant="outline"
              size="sm"
              aria-expanded={helper === "write"}
              onClick={() => setHelper(helper === "write" ? null : "write")}
            >
              <Sparkles aria-hidden="true" className="size-4" />
              {t("composer.writeWithAi")}
            </Button>
          </div>
        </div>
        {helper === "write" ? (
          <div className="rounded-ui border-primary bg-surface-muted flex flex-col gap-3 border p-3">
            <label htmlFor={`${id}-brief`} className="text-sm font-medium">
              {t("composer.brief")}
            </label>
            <textarea
              id={`${id}-brief`}
              value={brief}
              onChange={(e) => setBrief(e.target.value)}
              rows={2}
              maxLength={4000}
              placeholder={t("composer.briefExample")}
              className={input}
            />
            <div className="grid gap-3 sm:grid-cols-2">
              <label className="flex flex-col gap-1 text-sm">
                {t("composer.tone")}
                <select value={tone} onChange={(e) => setTone(e.target.value)} className={input}>
                  {(["friendly", "professional", "playful", "urgent"] as const).map((k) => (
                    <option key={k} value={k}>
                      {t(`composer.tones.${k}`)}
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex flex-col gap-1 text-sm">
                {t("composer.language")}
                <select
                  value={language}
                  onChange={(e) => setLanguage(e.target.value)}
                  className={input}
                >
                  <option value="">{t("composer.sameLanguage")}</option>
                  <option value="bn">বাংলা</option>
                  <option value="en">English</option>
                </select>
              </label>
            </div>
            <Button
              onClick={write}
              disabled={busy !== null || brief.trim() === ""}
              className="self-start"
            >
              <Wand2 aria-hidden="true" className="size-4" />
              {busy === "write" ? t("composer.writing") : t("composer.write")}
            </Button>
          </div>
        ) : null}
        <textarea
          id={`${id}-body`}
          value={body}
          onChange={(e) => setBody(e.target.value)}
          rows={6}
          aria-describedby={`${id}-count`}
          className={cn(input, "py-2")}
        />
        <p
          id={`${id}-count`}
          className={cn("text-right text-xs", count > limit ? "text-danger" : "text-text-muted")}
        >
          {t("composer.count", { n: count, max: limit })}
        </p>
      </div>

      <div className="flex flex-col gap-2">
        <span className="text-sm font-medium">
          {videoOk ? t("composer.pictureOrVideo") : t("composer.picture")}
        </span>
        {mediaId ? (
          <div className="relative w-fit">
            {isVideo ? (
              <video
                src={`/api/v1/tenants/${tenantId}/social/media/${mediaId}`}
                controls
                preload="metadata"
                aria-label={t("composer.videoAlt")}
                className="rounded-ui border-border max-h-56 border"
              />
            ) : (
              // eslint-disable-next-line @next/next/no-img-element -- private picture through the same-origin API
              <img
                src={`/api/v1/tenants/${tenantId}/social/media/${mediaId}`}
                alt={t("composer.pictureAlt")}
                className="rounded-ui border-border max-h-56 border object-contain"
              />
            )}
            <button
              type="button"
              onClick={() => {
                setMediaId(null);
                setMediaKind(null);
              }}
              className="bg-surface border-border absolute top-2 right-2 grid size-9 place-items-center rounded-full border shadow"
            >
              <X aria-hidden="true" className="size-4" />
              <span className="sr-only">{t("composer.removePicture")}</span>
            </button>
          </div>
        ) : (
          <div className="flex flex-wrap gap-2">
            <Button
              variant="outline"
              size="sm"
              disabled={busy !== null}
              onClick={() => fileRef.current?.click()}
            >
              <ImagePlus aria-hidden="true" className="size-4" />
              {busy === "upload"
                ? t("composer.uploading")
                : videoOk
                  ? t("composer.uploadAny")
                  : t("composer.upload")}
            </Button>
            <input
              ref={fileRef}
              type="file"
              accept={videoOk ? "image/png,image/jpeg,video/mp4" : "image/png,image/jpeg"}
              className="sr-only"
              tabIndex={-1}
              aria-label={t("composer.upload")}
              onChange={(e) => void upload(e.target.files?.[0])}
            />
            {pictureModels.length ? (
              <Button
                variant="outline"
                size="sm"
                aria-expanded={helper === "draw"}
                onClick={() => setHelper(helper === "draw" ? null : "draw")}
              >
                <Sparkles aria-hidden="true" className="size-4" />
                {t("composer.drawWithAi")}
              </Button>
            ) : null}
          </div>
        )}
        {helper === "draw" && !mediaId ? (
          <div className="rounded-ui border-primary bg-surface-muted flex flex-col gap-3 border p-3">
            <label htmlFor={`${id}-draw`} className="text-sm font-medium">
              {t("composer.drawWhat")}
            </label>
            <textarea
              id={`${id}-draw`}
              value={drawing}
              onChange={(e) => setDrawing(e.target.value)}
              rows={2}
              maxLength={4000}
              placeholder={t("composer.drawExample")}
              className={input}
            />
            <div
              className="flex flex-wrap gap-2"
              role="radiogroup"
              aria-label={t("composer.shape")}
            >
              {(["square", "portrait", "landscape"] as const).map((k) => (
                <label
                  key={k}
                  className={cn(
                    "rounded-ui border-border flex min-h-11 cursor-pointer items-center gap-2 border px-3 text-sm",
                    shape === k && "border-primary bg-surface",
                  )}
                >
                  <input
                    type="radio"
                    name={`${id}-shape`}
                    checked={shape === k}
                    onChange={() => setShape(k)}
                    className="accent-primary"
                  />
                  {t(`composer.shapes.${k}`)}
                </label>
              ))}
            </div>
            <Button
              onClick={draw}
              disabled={busy !== null || drawing.trim() === ""}
              className="self-start"
            >
              <Wand2 aria-hidden="true" className="size-4" />
              {busy === "draw" ? t("composer.drawing") : t("composer.draw")}
            </Button>
          </div>
        ) : null}
        {problem ? <p className="text-danger text-sm">{t(`composer.${problem}`)}</p> : null}
        {pictureNeeded ? (
          <p className="text-text-muted text-sm">
            {platforms.includes("youtube")
              ? t("composer.videoNeeded")
              : t("composer.pictureNeeded")}
          </p>
        ) : null}
      </div>

      <fieldset className="flex flex-col gap-2">
        <legend className="mb-2 text-sm font-medium">{t("composer.when")}</legend>
        <div className="flex flex-wrap gap-2">
          {(["now", "later"] as const).map((k) => (
            <label
              key={k}
              className={cn(
                "rounded-ui border-border flex min-h-11 cursor-pointer items-center gap-2 border px-3 text-sm",
                when === k && "border-primary bg-surface-muted font-medium",
              )}
            >
              <input
                type="radio"
                name={`${id}-when`}
                checked={when === k}
                onChange={() => setWhen(k)}
                className="accent-primary"
              />
              {k === "later" ? <CalendarClock aria-hidden="true" className="size-4" /> : null}
              {t(`composer.${k}`)}
            </label>
          ))}
        </div>
        {when === "later" ? (
          <label className="flex max-w-xs flex-col gap-1 text-sm">
            {t("composer.dateTime")}
            <input
              type="datetime-local"
              value={at}
              min={minLocal()}
              onChange={(e) => setAt(e.target.value)}
              className={input}
            />
          </label>
        ) : null}
      </fieldset>

      {error ? (
        <p role="alert" className="text-danger text-sm">
          {error}
        </p>
      ) : null}
      {done ? (
        <p role="status" className="text-success text-sm">
          {done}
        </p>
      ) : null}
      <div className="flex flex-col gap-1">
        <Button
          type="submit"
          className="self-start"
          disabled={
            busy !== null ||
            chosen.length === 0 ||
            count > limit ||
            (body.trim() === "" && !mediaId) ||
            pictureNeeded ||
            problem !== null ||
            (when === "later" && !at)
          }
        >
          <Send aria-hidden="true" className="size-4" />
          {busy === "post"
            ? t("composer.posting")
            : approval
              ? t("composer.submit")
              : t("composer.submitDirect")}
        </Button>
        <p className="text-text-muted text-xs">
          {approval ? t("composer.approvalNote") : t("composer.autoNote")}
        </p>
      </div>
    </form>
  );
}
