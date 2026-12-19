"use client";

import {
  Camera,
  ImageIcon,
  Mic,
  MicOff,
  Send,
  Settings2,
  Sparkles,
  Square,
  Trash2,
  Volume2,
  X,
} from "lucide-react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useEffect, useRef, useState } from "react";

import { apiCall, apiUpload } from "@dhabok/ui/api-client";
import {
  type KothaAction,
  type KothaLanguage,
  type KothaReply,
  type KothaSettings,
  type KothaStatus,
  type Listening,
  type Turn,
  forKeeping,
  forSending,
  kothaErrorKey,
  listenTick,
  loudness,
  pickModel,
  readSettings,
  readTurns,
  blobUrl,
} from "@/lib/kotha";
import { MAX_SECONDS, audioOutput, fetchSpeech, play, toWav, voiceErrorKey } from "@/lib/voice";

import { LiveTalk } from "./live";
import { save, useStored } from "./store";

type Mode = "idle" | "listening" | "thinking" | "speaking";
type Problem =
  | "notSetUp"
  | "credits"
  | "busy"
  | "photo"
  | "failed"
  | "mic"
  | "unsupported"
  | "nothing"
  | "voice";

let counter = 0;
function newId(): string {
  counter += 1;
  return `${counter}-${Math.random().toString(36).slice(2, 10)}`;
}

/** A photo made small enough to send: at most 1024 px, JPEG. */
async function shrink(file: File): Promise<string> {
  const bitmap = await createImageBitmap(file);
  const scale = Math.min(1, 1024 / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(bitmap.width * scale);
  canvas.height = Math.round(bitmap.height * scale);
  canvas.getContext("2d")?.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close();
  return canvas.toDataURL("image/jpeg", 0.8);
}

/** Kotha ko: talk, type or show a photo; it answers aloud and does work. */
export function Kotha({
  tenantId,
  status,
  userName,
}: {
  tenantId: string;
  status: KothaStatus;
  userName: string;
}) {
  const t = useTranslations("kotha");
  const router = useRouter();
  const saved = useStored(`dhabok.kotha.settings`, readSettings);
  const turns = useStored(`dhabok.kotha.turns.${tenantId}`, readTurns);
  const settings: KothaSettings = {
    ...saved,
    chat: pickModel(status.models.chat, saved.chat),
    listen: pickModel(status.models.listen, saved.listen),
    speak: pickModel(status.models.speak, saved.speak),
    image: pickModel(status.models.image, saved.image),
    live: pickModel(status.models.live ?? [], saved.live ?? ""),
  };
  const [mode, setMode] = useState<Mode>("idle");
  const [talkMode, setTalkMode] = useState(false);
  const [draft, setDraft] = useState("");
  const [photo, setPhoto] = useState<string | null>(null);
  const [preview, setPreview] = useState<string | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [pictures, setPictures] = useState<Record<string, string[]>>({});
  const [level, setLevel] = useState(0);
  const [showSettings, setShowSettings] = useState(false);
  const [liveOn, setLiveOn] = useState(false);
  const stopListening = useRef<(() => void) | null>(null);
  const stopSpeaking = useRef<(() => void) | null>(null);
  const talkRef = useRef(false);
  const turnsRef = useRef(turns);
  const endRef = useRef<HTMLDivElement | null>(null);
  const photoInput = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    turnsRef.current = turns;
    endRef.current?.scrollIntoView({ block: "nearest" });
  }, [turns]);

  useEffect(
    () => () => {
      talkRef.current = false;
      stopListening.current?.();
      stopSpeaking.current?.();
    },
    [],
  );

  const turnsKey = `dhabok.kotha.turns.${tenantId}`;
  const keep = (next: Turn[]) => {
    turnsRef.current = next;
    save(turnsKey, forKeeping(next));
  };
  const change = (patch: Partial<KothaSettings>) =>
    save("dhabok.kotha.settings", { ...saved, ...patch });

  /** Records until the person stops speaking (or presses stop); returns the words. */
  async function hear(): Promise<string | null> {
    if (typeof MediaRecorder === "undefined" || !navigator.mediaDevices?.getUserMedia) {
      setProblem("unsupported");
      return null;
    }
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true },
      });
    } catch {
      setProblem("mic");
      return null;
    }
    const ctx = audioOutput();
    const source = ctx.createMediaStreamSource(stream);
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 2048;
    source.connect(analyser);
    const samples = new Float32Array(analyser.fftSize);
    const chunks: Blob[] = [];
    const rec = new MediaRecorder(stream);
    rec.ondataavailable = (e) => {
      if (e.data.size > 0) chunks.push(e.data);
    };
    let state: Listening = { heard: false, quiet: 0 };
    let ticks = 0;
    const recorded = new Promise<Blob>((resolve) => {
      rec.onstop = () => resolve(new Blob(chunks, { type: rec.mimeType }));
    });
    const finish = () => {
      if (rec.state === "recording") rec.stop();
    };
    stopListening.current = finish;
    const timer = setInterval(() => {
      ticks += 1;
      analyser.getFloatTimeDomainData(samples);
      const now = loudness(samples);
      setLevel(now);
      const next = listenTick(state, now);
      state = next;
      if (next.stop || ticks >= (MAX_SECONDS - 1) * 10) finish();
    }, 100);
    rec.start();
    setMode("listening");
    const blob = await recorded;
    clearInterval(timer);
    source.disconnect();
    stream.getTracks().forEach((track) => track.stop());
    stopListening.current = null;
    setLevel(0);
    if (!state.heard) {
      setMode("idle");
      return null;
    }
    setMode("thinking");
    let wav: Blob;
    try {
      wav = await toWav(blob);
    } catch {
      setProblem("failed");
      setMode("idle");
      return null;
    }
    const query = new URLSearchParams();
    if (settings.language !== "auto") query.set("language", settings.language);
    if (settings.listen) query.set("model_id", settings.listen);
    const res = await apiUpload<{ text: string }>(
      "POST",
      `/tenants/${tenantId}/voice/transcribe${query.size ? `?${query}` : ""}`,
      wav,
    );
    if (!res.ok) {
      const key = voiceErrorKey(res.error);
      setProblem(key === "error.credits" ? "credits" : key === "error.busy" ? "busy" : "voice");
      setMode("idle");
      return null;
    }
    const text = res.data.text.trim();
    if (!text) {
      setProblem("nothing");
      setMode("idle");
    }
    return text || null;
  }

  async function speak(text: string) {
    if (!settings.readAloud || !status.speak || !text.trim()) return;
    setMode("speaking");
    const res = await fetchSpeech(tenantId, text, settings.speak || undefined);
    if ("error" in res) {
      setProblem("voice");
      return;
    }
    try {
      const playing = await play(res.audio);
      stopSpeaking.current = playing.stop;
      await playing.done;
    } catch {
      setProblem("voice");
    }
    stopSpeaking.current = null;
  }

  /** Sends what the person said or typed; answers, speaks, and acts. */
  async function ask(text: string, withPhoto: string | null): Promise<boolean> {
    setProblem(null);
    const mine: Turn = { id: newId(), role: "user", text, ...(withPhoto ? { photo: true } : {}) };
    const next = [...turnsRef.current, mine];
    keep(next);
    setMode("thinking");
    const res = await apiCall<KothaReply>("POST", `/tenants/${tenantId}/kotha-ko/messages`, {
      messages: forSending(next),
      photo: withPhoto,
      language: settings.language,
      model_id: settings.chat || null,
      picture_model_id: settings.image || null,
    });
    if (!res.ok) {
      setProblem(kothaErrorKey(res.error));
      setMode("idle");
      return false;
    }
    const answer: Turn = {
      id: newId(),
      role: "assistant",
      text: res.data.reply,
      ...(res.data.actions.length ? { actions: res.data.actions } : {}),
    };
    const drawn = res.data.actions.flatMap((a) => {
      const url = a.image ? blobUrl(a.image) : null;
      return url ? [url] : [];
    });
    if (drawn.length) setPictures((p) => ({ ...p, [answer.id]: drawn }));
    keep([...turnsRef.current, answer]);
    await speak(res.data.reply);
    setMode("idle");
    const open = res.data.actions.find((a) => a.kind === "page" && a.href);
    if (open?.href && res.data.actions.length === 1) {
      talkRef.current = false;
      setTalkMode(false);
      router.push(open.href);
      return false;
    }
    return true;
  }

  /** One spoken exchange; in talk mode, keeps listening after each answer. */
  async function talkOnce() {
    audioOutput();
    setProblem(null);
    do {
      const heard = await hear();
      if (!heard) break;
      const ok = await ask(heard, null);
      if (!ok) break;
    } while (talkRef.current);
    talkRef.current = false;
    setTalkMode(false);
    setMode("idle");
  }

  function onMic() {
    if (mode === "listening") {
      stopListening.current?.();
      return;
    }
    if (mode === "speaking") {
      stopSpeaking.current?.();
      return;
    }
    void talkOnce();
  }

  function toggleTalk() {
    if (talkMode) {
      talkRef.current = false;
      setTalkMode(false);
      stopListening.current?.();
      stopSpeaking.current?.();
      return;
    }
    talkRef.current = true;
    setTalkMode(true);
    if (mode === "idle") void talkOnce();
  }

  async function onSubmit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const text = draft.trim();
    if ((!text && !photo) || mode === "thinking") return;
    audioOutput();
    setDraft("");
    const sending = photo;
    setPhoto(null);
    setPreview(null);
    await ask(text || t("photoQuestion"), sending);
  }

  async function onPhoto(file: File | undefined) {
    if (!file) return;
    try {
      const small = await shrink(file);
      setPhoto(small);
      setPreview(blobUrl(small));
    } catch {
      setProblem("photo");
    }
  }

  /** A turn of a live conversation. */
  function liveTurn(role: "user" | "assistant", text: string, actions: KothaAction[]) {
    const turn: Turn = {
      id: newId(),
      role,
      text: text || (actions.length ? "…" : ""),
      ...(actions.length ? { actions } : {}),
    };
    if (!turn.text) return;
    const drawn = actions.flatMap((a) => {
      const url = a.image ? blobUrl(a.image) : null;
      return url ? [url] : [];
    });
    if (drawn.length) setPictures((p) => ({ ...p, [turn.id]: drawn }));
    keep([...turnsRef.current, turn]);
  }

  function clear() {
    keep([]);
    setPictures({});
  }

  const busy = mode === "thinking";
  const orbScale = mode === "listening" ? 1 + Math.min(level * 6, 0.35) : 1;
  const modeText = {
    idle: talkMode ? t("talkModeOn") : t("idle", { name: userName }),
    listening: t("listening"),
    thinking: t("thinking"),
    speaking: t("speaking"),
  }[mode];

  return (
    <div className="flex flex-col gap-6">
      <section
        aria-label={t("controls")}
        className="rounded-ui border-border bg-surface flex flex-col items-center gap-4 border p-6"
      >
        <button
          type="button"
          onClick={onMic}
          disabled={busy || liveOn || !status.listen}
          aria-label={
            mode === "listening"
              ? t("stopMic")
              : mode === "speaking"
                ? t("stopVoice")
                : t("startMic")
          }
          className="group relative grid size-36 place-items-center rounded-full focus-visible:outline-4 disabled:opacity-60"
        >
          <span
            aria-hidden="true"
            style={{ transform: `scale(${orbScale})` }}
            className={`absolute inset-0 rounded-full transition-transform duration-100 ${
              mode === "listening"
                ? "bg-danger/80 shadow-[0_0_40px_var(--color-danger)]"
                : mode === "speaking"
                  ? "bg-primary shadow-[0_0_40px_var(--color-primary)] motion-safe:animate-pulse"
                  : mode === "thinking"
                    ? "bg-primary/70 [border-radius:42%] motion-safe:animate-spin"
                    : "bg-primary shadow-[0_0_24px_var(--color-primary)] group-hover:scale-105"
            }`}
          />
          <span className="text-primary-fg relative">
            {mode === "listening" ? (
              <Square aria-hidden="true" className="size-10" />
            ) : mode === "speaking" ? (
              <Volume2 aria-hidden="true" className="size-10" />
            ) : mode === "thinking" ? (
              <Sparkles aria-hidden="true" className="size-10" />
            ) : (
              <Mic aria-hidden="true" className="size-10" />
            )}
          </span>
        </button>
        <p aria-live="polite" className="text-center font-medium">
          {modeText}
        </p>
        {status.live ? (
          <LiveTalk
            tenantId={tenantId}
            language={settings.language}
            model={settings.live ?? ""}
            picture={settings.image}
            maxSeconds={status.live_max_seconds ?? 900}
            onTurn={liveTurn}
            onActive={(on) => {
              setLiveOn(on);
              if (on) {
                talkRef.current = false;
                setTalkMode(false);
                stopListening.current?.();
                stopSpeaking.current?.();
              }
            }}
          />
        ) : null}
        {liveOn ? null : status.listen ? (
          <button
            type="button"
            onClick={toggleTalk}
            aria-pressed={talkMode}
            className={`rounded-ui inline-flex min-h-11 items-center gap-2 border px-4 text-sm font-medium ${
              talkMode
                ? "border-primary bg-primary text-primary-fg"
                : "border-border hover:bg-surface-muted"
            }`}
          >
            {talkMode ? (
              <MicOff aria-hidden="true" className="size-4" />
            ) : (
              <Mic aria-hidden="true" className="size-4" />
            )}
            {talkMode ? t("talkModeStop") : t("talkMode")}
          </button>
        ) : (
          <p className="text-text-muted text-center text-sm">{t("noListening")}</p>
        )}
        {problem ? (
          <p role="alert" className="text-danger text-center text-sm">
            {t(`problem.${problem}`)}
          </p>
        ) : null}
      </section>

      <section aria-labelledby="kotha-talk" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 id="kotha-talk" className="text-lg font-semibold">
            {t("conversation")}
          </h2>
          <span className="flex gap-2">
            <button
              type="button"
              onClick={() => setShowSettings((v) => !v)}
              aria-expanded={showSettings}
              aria-controls="kotha-settings"
              className="text-primary inline-flex min-h-11 items-center gap-1 text-sm underline-offset-4 hover:underline"
            >
              <Settings2 aria-hidden="true" className="size-4" />
              {t("settings")}
            </button>
            {turns.length ? (
              <button
                type="button"
                onClick={clear}
                className="text-text-muted inline-flex min-h-11 items-center gap-1 text-sm underline-offset-4 hover:underline"
              >
                <Trash2 aria-hidden="true" className="size-4" />
                {t("clear")}
              </button>
            ) : null}
          </span>
        </div>

        {showSettings ? (
          <Settings id="kotha-settings" status={status} settings={settings} change={change} />
        ) : null}

        {turns.length === 0 ? (
          <div className="text-text-muted flex flex-col gap-1 text-sm">
            <p>{t("empty")}</p>
            <ul className="list-inside list-disc">
              {status.can_start_goals ? <li>{t("exampleGoal")}</li> : null}
              <li>{t("exampleWaiting")}</li>
              {status.markets.length ? <li>{t("examplePrice")}</li> : null}
              {status.pictures ? <li>{t("examplePicture")}</li> : null}
              <li>{t("exampleOpen")}</li>
            </ul>
          </div>
        ) : (
          <ol className="flex flex-col gap-3">
            {turns.map((turn) => (
              <li
                key={turn.id}
                className={`flex flex-col gap-2 ${turn.role === "user" ? "items-end" : "items-start"}`}
              >
                <p
                  className={`rounded-ui max-w-[85%] px-3 py-2 break-words whitespace-pre-wrap ${
                    turn.role === "user" ? "bg-primary text-primary-fg" : "bg-surface-muted"
                  }`}
                >
                  <span className="sr-only">{turn.role === "user" ? t("you") : t("name")}: </span>
                  {turn.photo ? (
                    <ImageIcon aria-label={t("withPhoto")} className="mr-1 inline size-4" />
                  ) : null}
                  {turn.text}
                </p>
                {turn.actions?.map((a, i) => (
                  <ActionCard key={i} action={a} picture={pictures[turn.id]?.[0]} />
                ))}
              </li>
            ))}
          </ol>
        )}
        <div ref={endRef} />

        <form onSubmit={(e) => void onSubmit(e)} className="flex flex-col gap-2">
          {photo ? (
            <div className="flex items-center gap-2">
              {preview ? (
                // eslint-disable-next-line @next/next/no-img-element
                <img
                  src={preview}
                  alt={t("photoAttached")}
                  className="rounded-ui size-16 object-cover"
                />
              ) : null}
              <button
                type="button"
                onClick={() => {
                  setPhoto(null);
                  setPreview(null);
                }}
                className="text-text-muted inline-flex min-h-11 items-center gap-1 text-sm"
              >
                <X aria-hidden="true" className="size-4" />
                {t("removePhoto")}
              </button>
            </div>
          ) : null}
          <div className="flex gap-2">
            <label htmlFor="kotha-input" className="sr-only">
              {t("typeLabel")}
            </label>
            <input
              id="kotha-input"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              placeholder={t("typePlaceholder")}
              maxLength={4000}
              autoComplete="off"
              className="rounded-ui border-border bg-surface focus-visible:outline-primary min-h-11 min-w-0 flex-1 border px-3 text-base"
            />
            <input
              ref={photoInput}
              type="file"
              accept="image/jpeg,image/png,image/webp"
              className="sr-only"
              tabIndex={-1}
              aria-hidden="true"
              onChange={(e) => {
                void onPhoto(e.target.files?.[0]);
                e.target.value = "";
              }}
            />
            <button
              type="button"
              onClick={() => photoInput.current?.click()}
              aria-label={t("addPhoto")}
              className="rounded-ui border-border hover:bg-surface-muted grid min-h-11 min-w-11 place-items-center border"
            >
              <Camera aria-hidden="true" className="size-5" />
            </button>
            <button
              type="submit"
              disabled={busy || (!draft.trim() && !photo)}
              aria-label={t("send")}
              className="rounded-ui bg-primary text-primary-fg grid min-h-11 min-w-11 place-items-center disabled:opacity-60"
            >
              <Send aria-hidden="true" className="size-5" />
            </button>
          </div>
        </form>
        <p className="text-text-muted text-sm">{t("privacy")}</p>
      </section>
    </div>
  );
}

function ActionCard({ action, picture }: { action: KothaAction; picture: string | undefined }) {
  const t = useTranslations("kotha");
  if (action.kind === "picture") {
    return picture ? (
      <figure className="rounded-ui border-border flex max-w-sm flex-col gap-2 border p-2">
        {/* eslint-disable-next-line @next/next/no-img-element */}
        <img src={picture} alt={action.title} className="rounded-ui w-full" />
        <figcaption className="flex items-center justify-between gap-2 text-sm">
          <span className="text-text-muted line-clamp-2">{action.title}</span>
          <a
            href={picture}
            download="kotha-ko.png"
            className="text-primary underline-offset-4 hover:underline"
          >
            {t("download")}
          </a>
        </figcaption>
      </figure>
    ) : (
      <p className="text-text-muted text-sm">{t("pictureGone")}</p>
    );
  }
  const label =
    action.kind === "goal"
      ? t("actionGoal")
      : action.kind === "alert"
        ? t("actionAlert", { title: action.title })
        : action.kind === "social"
          ? t("actionSocial")
          : t("actionPage");
  return (
    <div className="rounded-ui border-border bg-surface flex max-w-[85%] flex-col gap-1 border px-3 py-2 text-sm">
      <span className="font-medium">{label}</span>
      {action.kind === "goal" || action.kind === "social" ? (
        <span className="text-text-muted line-clamp-3 whitespace-pre-line">{action.title}</span>
      ) : null}
      {action.href ? (
        <Link href={action.href} className="text-primary underline-offset-4 hover:underline">
          {action.kind === "goal"
            ? t("openGoal")
            : action.kind === "social"
              ? t("openSocial")
              : t("open")}
        </Link>
      ) : null}
    </div>
  );
}

function Settings({
  id,
  status,
  settings,
  change,
}: {
  id: string;
  status: KothaStatus;
  settings: KothaSettings;
  change: (patch: Partial<KothaSettings>) => void;
}) {
  const t = useTranslations("kotha");
  const select =
    "rounded-ui border-border bg-surface focus-visible:outline-primary min-h-11 w-full border px-3 text-base";
  const models = (
    key: "chat" | "listen" | "speak" | "image" | "live",
    list: KothaStatus["models"]["chat"],
  ) =>
    list.length === 0 ? null : (
      <label className="flex flex-col gap-1 text-sm font-medium">
        {t(`model.${key}`)}
        <select
          value={settings[key] ?? ""}
          onChange={(e) => change({ [key]: e.target.value })}
          className={select}
        >
          <option value="">{t("defaultModel")}</option>
          {list.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name}
            </option>
          ))}
        </select>
      </label>
    );
  return (
    <div id={id} className="rounded-ui border-border grid gap-4 border p-4 sm:grid-cols-2">
      <label className="flex flex-col gap-1 text-sm font-medium">
        {t("language")}
        <select
          value={settings.language}
          onChange={(e) => change({ language: e.target.value as KothaLanguage })}
          className={select}
        >
          <option value="auto">{t("languageAuto")}</option>
          <option value="bn">বাংলা</option>
          <option value="en">English</option>
        </select>
      </label>
      {models("chat", status.models.chat)}
      {models("listen", status.models.listen)}
      {models("speak", status.models.speak)}
      {models("image", status.models.image)}
      {models("live", status.models.live ?? [])}
      {status.speak ? (
        <label className="flex min-h-11 items-center gap-3 text-sm font-medium">
          <input
            type="checkbox"
            checked={settings.readAloud}
            onChange={(e) => change({ readAloud: e.target.checked })}
            className="size-4 accent-[var(--color-primary)]"
          />
          {t("readAloud")}
        </label>
      ) : null}
      <p className="text-text-muted text-sm sm:col-span-2">{t("settingsNote")}</p>
    </div>
  );
}
