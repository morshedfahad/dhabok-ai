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
  };
}

/** Error codes that have their own message under `errors.*`. Others fall back to `errors.generic`. */
const knownCodes = new Set([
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
]);

/** The `errors.*` message key for a failed request. */
export function errorMessageKey(error: ApiError): string {
  return knownCodes.has(error.code) ? error.code : "generic";
}

/** Field codes with their own message under `fieldErrors.<field>.<code>`. */
const knownFieldCodes: Record<string, readonly string[]> = {
  email: ["invalid"],
  password: ["too_short", "too_long", "too_personal", "breached"],
  new_password: ["too_short", "too_long", "too_personal", "breached"],
  display_name: ["invalid"],
  name: ["invalid"],
  role: ["invalid", "not_allowed_for_workspace"],
};

/** The `fieldErrors.*` key for one field error. Unknown codes fall back to `fieldErrors.invalid`. */
export function fieldMessageKey(error: FieldError): string {
  const codes = knownFieldCodes[error.field];
  return codes?.includes(error.code) ? `${error.field}.${error.code}` : "invalid";
}
