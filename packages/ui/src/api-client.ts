"use client";

import { parseApiError } from "./api-error";
import type { ApiResult } from "./types";

/** The CSRF cookie the API sets next to the HttpOnly session cookie (ADR-002). */
const CSRF_COOKIE = "dhabok_csrf";

function readCookie(name: string): string | null {
  for (const part of document.cookie.split(";")) {
    const [key, ...rest] = part.trim().split("=");
    if (key === name) return decodeURIComponent(rest.join("="));
  }
  return null;
}

async function toResult<T>(res: Response): Promise<ApiResult<T>> {
  const text = await res.text();
  let json: unknown = null;
  if (text) {
    try {
      json = JSON.parse(text);
    } catch {
      json = null;
    }
  }
  if (!res.ok) return { ok: false, error: parseApiError(res.status, json) };
  return { ok: true, status: res.status, data: json as T };
}

/**
 * Calls the API through the web app's same-origin proxy (`/api/v1/*`, ADR-011).
 * Sends the CSRF token on every request; the API ignores it where it isn't needed.
 * Never throws: network failures become `{ ok: false, error: { code: "network" } }`.
 */
export async function apiCall<T = unknown>(
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE",
  path: string,
  body?: unknown,
): Promise<ApiResult<T>> {
  const headers: Record<string, string> = { accept: "application/json" };
  if (body !== undefined) headers["content-type"] = "application/json";
  const csrf = readCookie(CSRF_COOKIE);
  if (csrf) headers["x-csrf-token"] = csrf;

  let res: Response;
  try {
    res = await fetch(`/api/v1${path}`, {
      method,
      headers,
      body: body === undefined ? null : JSON.stringify(body),
      credentials: "same-origin",
      cache: "no-store",
    });
  } catch {
    return { ok: false, error: parseApiError(0, null) };
  }

  return toResult<T>(res);
}

/**
 * Sends a file as the request body, with its own content type (for example a
 * logo). Same CSRF handling and error shape as `apiCall`.
 */
export async function apiUpload<T = unknown>(
  method: "PUT" | "POST",
  path: string,
  file: Blob,
): Promise<ApiResult<T>> {
  const headers: Record<string, string> = {
    accept: "application/json",
    "content-type": file.type || "application/octet-stream",
  };
  const csrf = readCookie(CSRF_COOKIE);
  if (csrf) headers["x-csrf-token"] = csrf;
  let res: Response;
  try {
    res = await fetch(`/api/v1${path}`, {
      method,
      headers,
      body: file,
      credentials: "same-origin",
      cache: "no-store",
    });
  } catch {
    return { ok: false, error: parseApiError(0, null) };
  }
  return toResult<T>(res);
}

/** One server-sent event: its name and parsed JSON data. */
export interface StreamEvent {
  event: string;
  data: unknown;
}

/** Splits server-sent events out of `buffer`; returns them and the unfinished rest. */
export function parseEvents(buffer: string): { events: StreamEvent[]; rest: string } {
  const blocks = buffer.replace(/\r\n/g, "\n").split("\n\n");
  const rest = blocks.pop() ?? "";
  const events: StreamEvent[] = [];
  for (const block of blocks) {
    let event = "message";
    const data: string[] = [];
    for (const line of block.split("\n")) {
      if (line.startsWith("event:")) event = line.slice(6).trim();
      else if (line.startsWith("data:")) data.push(line.slice(5).trimStart());
    }
    if (data.length === 0) continue;
    try {
      events.push({ event, data: JSON.parse(data.join("\n")) });
    } catch {
      // Not JSON: skip it.
    }
  }
  return { events, rest };
}

/**
 * POSTs and reads a reply streamed as server-sent events, calling `onEvent`
 * for each one as it arrives. Errors before the stream starts come back like
 * `apiCall`'s; a stream that breaks off is a `network` error.
 */
export async function apiStream(
  path: string,
  body: unknown,
  onEvent: (e: StreamEvent) => void,
): Promise<ApiResult<null>> {
  const headers: Record<string, string> = {
    accept: "text/event-stream",
    "content-type": "application/json",
  };
  const csrf = readCookie(CSRF_COOKIE);
  if (csrf) headers["x-csrf-token"] = csrf;
  let res: Response;
  try {
    res = await fetch(`/api/v1${path}`, {
      method: "POST",
      headers,
      body: JSON.stringify(body),
      credentials: "same-origin",
      cache: "no-store",
    });
  } catch {
    return { ok: false, error: parseApiError(0, null) };
  }
  if (!res.ok || !res.body) return toResult<null>(res);
  const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = "";
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      const parsed = parseEvents(buffer + value);
      buffer = parsed.rest;
      parsed.events.forEach(onEvent);
    }
  } catch {
    return { ok: false, error: parseApiError(0, null) };
  }
  parseEvents(`${buffer}\n\n`).events.forEach(onEvent);
  return { ok: true, status: res.status, data: null };
}
