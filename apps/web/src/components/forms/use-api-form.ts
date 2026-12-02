"use client";

import { useTranslations } from "next-intl";
import { useState } from "react";

import { errorMessageKey, fieldMessageKey } from "@/lib/api-error";
import { loose } from "@/lib/i18n-dynamic";
import type { ApiError, ApiResult } from "@/lib/types";

/**
 * Pending state and translated errors for a form that calls the API.
 * `submit` runs the request; on failure the form shows a summary message and
 * per-field messages. Field names follow the API (`email`, `password`, …).
 */
export function useApiForm() {
  const te = loose(useTranslations("errors"));
  const tf = loose(useTranslations("fieldErrors"));
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);

  /**
   * Runs the request. Resolves to `{ data }` on success (data may be null for
   * "204 No Content" responses) and to `null` on failure, so callers check
   * success with `if (result)` regardless of the response body.
   */
  async function submit<T>(request: () => Promise<ApiResult<T>>): Promise<{ data: T } | null> {
    setPending(true);
    setError(null);
    const res = await request();
    setPending(false);
    if (res.ok) return { data: res.data };
    setError(res.error);
    return null;
  }

  function fieldError(name: string): string | undefined {
    const f = error?.fields.find((e) => e.field === name);
    return f ? tf(fieldMessageKey(f)) : undefined;
  }

  const message = error ? te(errorMessageKey(error)) : null;

  return { pending, error, message, submit, fieldError, setError };
}

/** Reads a trimmed string from form data. */
export function formString(form: FormData, name: string): string {
  return formRaw(form, name).trim();
}

/** Reads a string exactly as typed (for passwords, where spaces count). */
export function formRaw(form: FormData, name: string): string {
  const v = form.get(name);
  return typeof v === "string" ? v : "";
}
