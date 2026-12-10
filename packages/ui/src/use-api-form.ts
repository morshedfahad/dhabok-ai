"use client";

import { useTranslations } from "next-intl";
import { useState } from "react";

import { errorMessageKey, type FieldCodes, fieldMessageKey } from "./api-error";
import { loose } from "./i18n-dynamic";
import type { ApiError, ApiResult } from "./types";

/**
 * Pending state and translated errors for a form that calls the API.
 * `submit` runs the request; on failure the form shows a summary message and
 * per-field messages. Field names follow the API (`email`, `password`, …).
 * `fieldCodes` adds the app's own fields and codes to the shared ones.
 */
export function useApiForm({ fieldCodes }: { fieldCodes?: FieldCodes } = {}) {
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
    return f ? tf(fieldMessageKey(f, fieldCodes)) : undefined;
  }

  // A missing module is named when the app has words for it.
  const moduleKey = (error?.details as { module?: unknown } | null | undefined)?.module;
  const missing =
    error?.code === "module_not_enabled" && typeof moduleKey === "string"
      ? `moduleMissing.${moduleKey}`
      : null;
  const message = error
    ? missing && te.has(missing)
      ? te(missing)
      : te(errorMessageKey(error))
    : null;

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
