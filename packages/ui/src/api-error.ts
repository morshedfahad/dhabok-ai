import type { ApiError, FieldError } from "./types";

/** Turns any API response body into an `ApiError`, tolerating unexpected shapes. */
export function parseApiError(status: number, body: unknown): ApiError {
  const error =
    typeof body === "object" && body !== null && "error" in body
      ? (body as { error: unknown }).error
      : null;
  const e = (typeof error === "object" && error !== null ? error : {}) as Record<string, unknown>;
  const details = (typeof e.details === "object" && e.details !== null ? e.details : {}) as Record<
    string,
    unknown
  >;
  const fields = Array.isArray(details.fields)
    ? details.fields.filter(
        (f): f is FieldError =>
          typeof f === "object" &&
          f !== null &&
          typeof (f as FieldError).field === "string" &&
          typeof (f as FieldError).code === "string",
      )
    : [];
  return {
    status,
    code: typeof e.code === "string" ? e.code : status === 0 ? "network" : "internal",
    fields,
    requestId: typeof e.request_id === "string" ? e.request_id : null,
    ...(Object.keys(details).length > 0 ? { details } : {}),
  };
}

/**
 * Error codes that have their own message under `errors.*` in every app's
 * catalogue (checked by each app's messages test). Others fall back to
 * `errors.generic`.
 */
export const knownErrorCodes = [
  "network",
  "validation_failed",
  "invalid_token",
  "unauthenticated",
  "invalid_credentials",
  "email_not_verified",
  "forbidden",
  "not_found",
  "conflict",
  "rate_limited",
  "service_unavailable",
  "mfa_required",
  "invalid_mfa_code",
  "sign_up_closed",
  "module_not_enabled",
  "insufficient_credits",
] as const;
const knownCodes = new Set<string>(knownErrorCodes);

/** The `errors.*` message key for a failed request. */
export function errorMessageKey(error: ApiError): string {
  return knownCodes.has(error.code) ? error.code : "generic";
}

/** Field codes with their own message under `fieldErrors.<field>.<code>`. */
export const knownFieldCodes: Record<string, readonly string[]> = {
  email: ["invalid"],
  password: ["too_short", "too_long", "too_personal", "breached"],
  new_password: ["too_short", "too_long", "too_personal", "breached"],
  display_name: ["invalid"],
  name: ["invalid"],
  role: ["invalid", "not_allowed_for_workspace"],
};

/** Field codes one app adds to {@link knownFieldCodes} for its own forms. */
export type FieldCodes = Record<string, readonly string[]>;

/**
 * The `fieldErrors.*` key for one field error. Unknown codes fall back to
 * `fieldErrors.invalid`. `extra` adds an app's own fields and codes.
 */
export function fieldMessageKey(error: FieldError, extra: FieldCodes = {}): string {
  const codes = extra[error.field] ?? knownFieldCodes[error.field];
  return codes?.includes(error.code) ? `${error.field}.${error.code}` : "invalid";
}
