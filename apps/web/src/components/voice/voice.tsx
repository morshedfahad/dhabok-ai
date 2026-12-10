"use client";

import { Mic, Square, Volume2, VolumeX } from "lucide-react";
import { useLocale, useTranslations } from "next-intl";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";

import { apiCall, apiUpload } from "@dhabok/ui/api-client";
import {
  MAX_SECONDS,
  audioOutput,
  fetchSpeech,
  play,
  toWav,
  voiceErrorKey,
  voiceLanguage,
  type VoiceErrorKey,
} from "@/lib/voice";

interface VoiceStatus {
  listen: boolean;
  speak: boolean;
  max_seconds: number;
}

const cache = new Map<string, Promise<VoiceStatus | null>>();

/** What voice features the organization can use (asked once per page load). */
export function useVoiceStatus(tenantId: string): VoiceStatus | null {
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  useEffect(() => {
    let live = true;
    let request = cache.get(tenantId);
    if (!request) {
      request = apiCall<VoiceStatus>("GET", `/tenants/${tenantId}/voice`).then((r) =>
        r.ok ? r.data : null,
      );
      cache.set(tenantId, request);
    }
    void request.then((s) => {
      if (live) setStatus(s);
    });
    return () => {
      live = false;
    };
  }, [tenantId]);
  return status;
}

type MicState = "idle" | "recording" | "working";

/**
 * Speak instead of typing: records up to 30 seconds, then hands the words
 * to `onText`. Shown only when listening is set up. The person still reads
 * and sends the words themselves.
 */
export function MicButton({
  tenantId,
  onText,
  disabled = false,
}: {
  tenantId: string;
  onText: (text: string) => void;
  disabled?: boolean;
}) {
  const t = useTranslations("voice");
  const locale = useLocale();
  const status = useVoiceStatus(tenantId);
  const [language, setLanguage] = useState<"bn" | "en">(() => voiceLanguage(locale));
  const [state, setState] = useState<MicState>("idle");
  const [seconds, setSeconds] = useState(0);
  const [problem, setProblem] = useState<VoiceErrorKey | "error.nothing" | null>(null);
  const recorder = useRef<MediaRecorder | null>(null);
  const timer = useRef<ReturnType<typeof setInterval> | null>(null);

  useEffect(
    () => () => {
      if (timer.current) clearInterval(timer.current);
      recorder.current?.stream.getTracks().forEach((track) => track.stop());
    },
    [],
  );

  if (!status?.listen) return null;

  async function start() {
    setProblem(null);
    if (typeof MediaRecorder === "undefined" || !navigator.mediaDevices?.getUserMedia) {
      setProblem("error.unsupported");
      return;
    }
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    } catch {
      setProblem("error.mic");
      return;
    }
    const chunks: Blob[] = [];
    const rec = new MediaRecorder(stream);
    recorder.current = rec;
    rec.ondataavailable = (e) => {
      if (e.data.size > 0) chunks.push(e.data);
    };
    rec.onstop = () => {
      stream.getTracks().forEach((track) => track.stop());
      if (timer.current) clearInterval(timer.current);
      void finish(new Blob(chunks, { type: rec.mimeType }));
    };
    rec.start();
    setSeconds(0);
    setState("recording");
    let elapsed = 0;
    timer.current = setInterval(() => {
      elapsed += 1;
      setSeconds(elapsed);
      if (elapsed >= MAX_SECONDS - 1 && rec.state === "recording") rec.stop();
    }, 1000);
  }

  function stop() {
    if (recorder.current?.state === "recording") recorder.current.stop();
  }

  async function finish(recording: Blob) {
    setState("working");
    let wav: Blob;
    try {
      wav = await toWav(recording);
    } catch {
      setProblem("error.other");
      setState("idle");
      return;
    }
    const res = await apiUpload<{ text: string }>(
      "POST",
      `/tenants/${tenantId}/voice/transcribe?language=${language}`,
      wav,
    );
    setState("idle");
    if (!res.ok) {
      setProblem(voiceErrorKey(res.error));
      return;
    }
    const text = res.data.text.trim();
    if (text) onText(text);
    else setProblem("error.nothing");
  }

  const recording = state === "recording";
  return (
    <div className="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onClick={recording ? stop : () => void start()}
        disabled={disabled || state === "working"}
        aria-pressed={recording}
        className={`rounded-ui inline-flex min-h-11 items-center gap-2 border px-3 text-sm font-medium disabled:opacity-60 ${
          recording ? "border-danger bg-danger text-white" : "border-border hover:bg-surface-muted"
        }`}
      >
        {recording ? (
          <Square aria-hidden="true" className="size-4" />
        ) : (
          <Mic aria-hidden="true" className="size-4" />
        )}
        {recording
          ? t("stop", { seconds: MAX_SECONDS - seconds })
          : state === "working"
            ? t("working")
            : t("speak")}
      </button>
      <button
        type="button"
        onClick={() => setLanguage((l) => (l === "bn" ? "en" : "bn"))}
        disabled={recording || state === "working"}
        aria-label={t("languageLabel", { language: t(`language.${language}`) })}
        className="border-border hover:bg-surface-muted min-h-11 rounded-full border px-3 text-sm"
      >
        {t(`language.${language}`)}
      </button>
      <span aria-live="polite" className="text-sm">
        {recording ? <span className="text-text-muted">{t("recording")}</span> : null}
        {problem ? <span className="text-danger">{t(problem)}</span> : null}
      </span>
    </div>
  );
}

/** Reads one text aloud, with a stop button while it plays. */
export function ListenButton({ tenantId, text }: { tenantId: string; text: string }) {
  const t = useTranslations("voice");
  const status = useVoiceStatus(tenantId);
  const [state, setState] = useState<"idle" | "loading" | "playing">("idle");
  const [problem, setProblem] = useState<VoiceErrorKey | null>(null);
  const stopper = useRef<(() => void) | null>(null);

  useEffect(() => () => stopper.current?.(), []);

  if (!status?.speak || !text.trim()) return null;

  async function listen() {
    setProblem(null);
    audioOutput();
    setState("loading");
    const res = await fetchSpeech(tenantId, text);
    if ("error" in res) {
      setProblem(res.error);
      setState("idle");
      return;
    }
    try {
      const playing = await play(res.audio);
      stopper.current = playing.stop;
      setState("playing");
      await playing.done;
    } catch {
      setProblem("error.other");
    }
    stopper.current = null;
    setState("idle");
  }

  return (
    <span className="inline-flex items-center gap-2">
      <button
        type="button"
        onClick={state === "playing" ? () => stopper.current?.() : () => void listen()}
        disabled={state === "loading"}
        className="text-primary inline-flex min-h-11 items-center gap-1 text-sm underline-offset-4 hover:underline disabled:opacity-60"
      >
        {state === "playing" ? (
          <VolumeX aria-hidden="true" className="size-4" />
        ) : (
          <Volume2 aria-hidden="true" className="size-4" />
        )}
        {state === "playing"
          ? t("stopListening")
          : state === "loading"
            ? t("loading")
            : t("listen")}
      </button>
      {problem ? (
        <span role="alert" className="text-danger text-sm">
          {t(problem)}
        </span>
      ) : null}
    </span>
  );
}

const AUTOPLAY_KEY = "dhabok.voice.readAloud";
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  window.addEventListener("storage", listener);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", listener);
  };
}

/** "Read answers aloud": a switch remembered on this device. */
export function useReadAloud(): [boolean, (on: boolean) => void] {
  const on = useSyncExternalStore(
    subscribe,
    () => window.localStorage.getItem(AUTOPLAY_KEY) === "1",
    () => false,
  );
  return [
    on,
    (value: boolean) => {
      if (value) audioOutput();
      window.localStorage.setItem(AUTOPLAY_KEY, value ? "1" : "0");
      listeners.forEach((l) => l());
    },
  ];
}

/** Reads `text` aloud once, when it arrives and reading aloud is on. */
export async function speakNow(tenantId: string, text: string): Promise<VoiceErrorKey | null> {
  const res = await fetchSpeech(tenantId, text);
  if ("error" in res) return res.error;
  try {
    await (
      await play(res.audio)
    ).done;
    return null;
  } catch {
    return "error.other";
  }
}
