"use client";

import {
  AudioLines,
  Camera,
  CameraOff,
  Mic,
  MicOff,
  MonitorUp,
  PhoneOff,
  Radio,
} from "lucide-react";
import { useTranslations } from "next-intl";

import { loose } from "@dhabok/ui/i18n-dynamic";
import { useEffect, useRef, useState } from "react";

import type { KothaAction } from "@/lib/kotha";
import {
  LIVE_RATE,
  LOOK_MAX_CHARS,
  type LiveEvent,
  fromPcm16,
  liveEndKey,
  liveUrl,
  lookSize,
  toPcm16,
} from "@/lib/live";

/** Page-side reasons, then the server's. */
function endKey(reason: string): string {
  return ["couldNotStart", "mic", "unsupported"].includes(reason) ? reason : liveEndKey(reason);
}

type Sharing = "camera" | "screen";

type LiveState = "off" | "connecting" | "listening" | "hearing" | "thinking" | "speaking";

interface Session {
  ws: WebSocket;
  ctx: AudioContext;
  stream: MediaStream;
  processor: ScriptProcessorNode;
  /** When the next reply chunk starts (AudioContext time). */
  next: number;
  /** When the reply being heard started, or null. */
  replyStart: number | null;
  sources: AudioBufferSourceNode[];
  muted: boolean;
}

/**
 * A live, hands-free conversation with Kotha ko. What the person says and
 * what Kotha ko answers become turns of the conversation (`onTurn`).
 */
export function LiveTalk({
  tenantId,
  language,
  model,
  picture,
  maxSeconds,
  onTurn,
  onActive,
}: {
  tenantId: string;
  language: string;
  model: string;
  picture: string;
  maxSeconds: number;
  onTurn: (role: "user" | "assistant", text: string, actions: KothaAction[]) => void;
  onActive: (active: boolean) => void;
}) {
  const t = useTranslations("kotha.live");
  const [state, setState] = useState<LiveState>("off");
  const [muted, setMuted] = useState(false);
  const [saying, setSaying] = useState("");
  const [ended, setEnded] = useState<string | null>(null);
  const [left, setLeft] = useState(maxSeconds);
  const session = useRef<Session | null>(null);
  const reply = useRef<{ text: string; actions: KothaAction[] }>({ text: "", actions: [] });
  const ready = useRef(false);
  const [sharing, setSharing] = useState<Sharing | null>(null);
  const [shareProblem, setShareProblem] = useState<string | null>(null);
  const video = useRef<HTMLVideoElement | null>(null);
  const shared = useRef<MediaStream | null>(null);

  /** Sends what the camera or screen shows now. */
  function look() {
    const s = session.current;
    const v = video.current;
    if (!s || !v || !shared.current || s.ws.readyState !== WebSocket.OPEN || !v.videoWidth) return;
    const { width, height } = lookSize(v.videoWidth, v.videoHeight);
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    canvas.getContext("2d")?.drawImage(v, 0, 0, width, height);
    const image = canvas.toDataURL("image/jpeg", 0.6);
    if (image.length <= LOOK_MAX_CHARS) s.ws.send(JSON.stringify({ type: "look", image }));
  }

  function stopSharing() {
    shared.current?.getTracks().forEach((track) => track.stop());
    shared.current = null;
    if (video.current) video.current.srcObject = null;
    setSharing(null);
  }

  async function share(kind: Sharing) {
    setShareProblem(null);
    if (sharing === kind) {
      stopSharing();
      return;
    }
    stopSharing();
    let stream: MediaStream;
    try {
      stream =
        kind === "camera"
          ? await navigator.mediaDevices.getUserMedia({
              video: { facingMode: "environment", width: { ideal: 1280 } },
            })
          : await navigator.mediaDevices.getDisplayMedia({ video: true });
    } catch {
      setShareProblem(kind === "camera" ? "camera" : "screen");
      return;
    }
    shared.current = stream;
    stream.getVideoTracks()[0]?.addEventListener("ended", stopSharing);
    setSharing(kind);
    const v = video.current;
    if (v) {
      v.srcObject = stream;
      await v.play().catch(() => undefined);
      // The first picture once the video shows something.
      setTimeout(look, 700);
    }
  }

  function stopPlaying(): number {
    const s = session.current;
    if (!s) return 0;
    const heard = s.replyStart === null ? 0 : Math.max(0, s.ctx.currentTime - s.replyStart);
    for (const src of s.sources) {
      try {
        src.stop();
      } catch {
        // Already ended.
      }
    }
    s.sources = [];
    s.next = s.ctx.currentTime;
    s.replyStart = null;
    return Math.round(heard * 1000);
  }

  function finishReply() {
    const { text, actions } = reply.current;
    if (text.trim() || actions.length) onTurn("assistant", text.trim(), actions);
    reply.current = { text: "", actions: [] };
    setSaying("");
  }

  function close(reason: string | null) {
    stopSharing();
    const s = session.current;
    session.current = null;
    if (s) {
      stopPlaying();
      s.processor.disconnect();
      s.stream.getTracks().forEach((track) => track.stop());
      void s.ctx.close();
      if (s.ws.readyState === WebSocket.OPEN) {
        s.ws.send(JSON.stringify({ type: "stop" }));
        s.ws.close();
      } else if (s.ws.readyState === WebSocket.CONNECTING) {
        s.ws.close();
      }
    }
    finishReply();
    setState("off");
    setMuted(false);
    onActive(false);
    if (reason) setEnded(reason);
  }

  useEffect(
    () => () => {
      // Leaving the page: hang up without updating anything.
      const s = session.current;
      session.current = null;
      shared.current?.getTracks().forEach((track) => track.stop());
      if (!s) return;
      s.processor.disconnect();
      s.stream.getTracks().forEach((track) => track.stop());
      void s.ctx.close();
      if (s.ws.readyState === WebSocket.OPEN) s.ws.close();
    },
    [],
  );

  useEffect(() => {
    if (state === "off" || state === "connecting") return;
    const timer = setInterval(() => setLeft((v) => Math.max(0, v - 1)), 1000);
    return () => clearInterval(timer);
  }, [state]);

  function play(bytes: ArrayBuffer) {
    const s = session.current;
    if (!s) return;
    const samples = fromPcm16(bytes);
    if (!samples.length) return;
    const buffer = s.ctx.createBuffer(1, samples.length, LIVE_RATE);
    buffer.copyToChannel(samples, 0);
    const src = s.ctx.createBufferSource();
    src.buffer = buffer;
    src.connect(s.ctx.destination);
    const at = Math.max(s.ctx.currentTime + 0.05, s.next);
    if (s.replyStart === null) s.replyStart = at;
    src.start(at);
    s.next = at + buffer.duration;
    s.sources.push(src);
    src.onended = () => {
      if (!session.current) return;
      session.current.sources = session.current.sources.filter((x) => x !== src);
      if (session.current.sources.length === 0) {
        session.current.replyStart = null;
        setState((v) => (v === "speaking" ? "listening" : v));
      }
    };
    setState("speaking");
  }

  function onEvent(e: LiveEvent) {
    const s = session.current;
    switch (e.type) {
      case "ready":
        ready.current = true;
        setLeft(e.max_seconds);
        setState("listening");
        break;
      case "listening": {
        // The person speaks: stop the reply and say how much was heard.
        const playing = (s?.sources.length ?? 0) > 0;
        const ms = stopPlaying();
        if (playing && s?.ws.readyState === WebSocket.OPEN) {
          s.ws.send(JSON.stringify({ type: "heard", ms }));
        }
        finishReply();
        setState("hearing");
        // What they show goes with what they say.
        look();
        break;
      }
      case "thinking":
        setState("thinking");
        break;
      case "you":
        onTurn("user", e.text, []);
        break;
      case "say":
        reply.current.text += e.delta;
        setSaying(reply.current.text);
        break;
      case "action":
        reply.current.actions.push(e.action);
        break;
      case "done":
        if (!reply.current.text && reply.current.actions.length === 0) break;
        // A reply that called actions continues; keep its words together.
        if (reply.current.text) finishReply();
        break;
      case "ended":
        close(e.reason);
        break;
      case "error":
        if (e.reason === "no_pictures") {
          stopSharing();
          setShareProblem("noPictures");
        }
        break;
    }
  }

  async function start() {
    setEnded(null);
    if (!navigator.mediaDevices?.getUserMedia || typeof WebSocket === "undefined") {
      setEnded("unsupported");
      return;
    }
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
      });
    } catch {
      setEnded("mic");
      return;
    }
    const ctx = new AudioContext();
    await ctx.resume();
    const ws = new WebSocket(liveUrl(window.location, tenantId, { language, model, picture }));
    ws.binaryType = "arraybuffer";
    const source = ctx.createMediaStreamSource(stream);
    // ScriptProcessor works everywhere without loading a separate script.
    const processor = ctx.createScriptProcessor(4096, 1, 1);
    const silent = ctx.createGain();
    silent.gain.value = 0;
    source.connect(processor);
    processor.connect(silent);
    silent.connect(ctx.destination);
    processor.onaudioprocess = (ev) => {
      const s = session.current;
      if (!s || s.muted || !ready.current || ws.readyState !== WebSocket.OPEN) return;
      const pcm = toPcm16(ev.inputBuffer.getChannelData(0), ctx.sampleRate);
      ws.send(pcm.buffer);
    };
    session.current = {
      ws,
      ctx,
      stream,
      processor,
      next: 0,
      replyStart: null,
      sources: [],
      muted: false,
    };
    ready.current = false;
    setState("connecting");
    onActive(true);
    ws.onmessage = (m) => {
      if (m.data instanceof ArrayBuffer) play(m.data);
      else {
        try {
          onEvent(JSON.parse(String(m.data)) as LiveEvent);
        } catch {
          // Not for us.
        }
      }
    };
    ws.onclose = () => {
      if (session.current?.ws === ws) close(ready.current ? "failed" : "couldNotStart");
    };
  }

  function toggleMute() {
    const s = session.current;
    if (!s) return;
    s.muted = !s.muted;
    setMuted(s.muted);
  }

  const active = state !== "off";
  const minutes = Math.floor(left / 60);
  const seconds = String(left % 60).padStart(2, "0");

  return (
    <div className="flex w-full flex-col items-center gap-3">
      {active ? (
        <>
          <p aria-live="polite" className="flex items-center gap-2 text-center font-medium">
            <AudioLines
              aria-hidden="true"
              className={`text-primary size-5 ${state === "speaking" || state === "hearing" ? "motion-safe:animate-pulse" : ""}`}
            />
            {loose(t)(`state.${state}`)}
            {state !== "connecting" ? (
              <span className="text-text-muted text-sm tabular-nums">
                {t("left", { time: `${minutes}:${seconds}` })}
              </span>
            ) : null}
          </p>
          {saying ? (
            <p className="text-text-muted max-w-prose text-center text-sm" aria-live="off">
              {saying}
            </p>
          ) : null}
          <div className="flex flex-wrap justify-center gap-2">
            <button
              type="button"
              onClick={toggleMute}
              aria-pressed={muted}
              className="rounded-ui border-border hover:bg-surface-muted inline-flex min-h-11 items-center gap-2 border px-4 text-sm font-medium"
            >
              {muted ? (
                <MicOff aria-hidden="true" className="size-4" />
              ) : (
                <Mic aria-hidden="true" className="size-4" />
              )}
              {muted ? t("unmute") : t("mute")}
            </button>
            <button
              type="button"
              onClick={() => void share("camera")}
              aria-pressed={sharing === "camera"}
              className="rounded-ui border-border hover:bg-surface-muted inline-flex min-h-11 items-center gap-2 border px-4 text-sm font-medium"
            >
              {sharing === "camera" ? (
                <CameraOff aria-hidden="true" className="size-4" />
              ) : (
                <Camera aria-hidden="true" className="size-4" />
              )}
              {sharing === "camera" ? t("cameraOff") : t("camera")}
            </button>
            {typeof navigator !== "undefined" &&
            "getDisplayMedia" in (navigator.mediaDevices ?? {}) ? (
              <button
                type="button"
                onClick={() => void share("screen")}
                aria-pressed={sharing === "screen"}
                className="rounded-ui border-border hover:bg-surface-muted inline-flex min-h-11 items-center gap-2 border px-4 text-sm font-medium"
              >
                <MonitorUp aria-hidden="true" className="size-4" />
                {sharing === "screen" ? t("screenOff") : t("screen")}
              </button>
            ) : null}
            <button
              type="button"
              onClick={() => close("stopped")}
              className="rounded-ui bg-danger inline-flex min-h-11 items-center gap-2 px-4 text-sm font-medium text-white"
            >
              <PhoneOff aria-hidden="true" className="size-4" />
              {t("hangUp")}
            </button>
          </div>
          <video
            ref={video}
            muted
            playsInline
            aria-label={sharing === "screen" ? t("screenPreview") : t("cameraPreview")}
            className={sharing ? "rounded-ui border-border max-h-48 max-w-full border" : "hidden"}
          />
          {sharing ? (
            <p className="text-text-muted text-center text-xs">{t("sharingNote")}</p>
          ) : null}
          {shareProblem ? (
            <p role="alert" className="text-danger text-center text-sm">
              {loose(t)(`share.${shareProblem}`)}
            </p>
          ) : null}
        </>
      ) : (
        <button
          type="button"
          onClick={() => void start()}
          className="rounded-ui border-primary text-primary hover:bg-surface-muted inline-flex min-h-11 items-center gap-2 border px-4 text-sm font-medium"
        >
          <Radio aria-hidden="true" className="size-4" />
          {t("start")}
        </button>
      )}
      {!active && ended ? (
        <p
          role={ended === "stopped" ? "status" : "alert"}
          className="text-text-muted text-center text-sm"
        >
          {loose(t)(`end.${endKey(ended)}`)}
        </p>
      ) : null}
    </div>
  );
}
