/**
 * API shapes shared by the web and admin apps (see apps/api/openapi.json).
 * Only the fields the apps read are listed.
 */

export interface UserView {
  id: string;
  email: string;
  display_name: string;
  locale: string;
  email_verified: boolean;
}

export interface SessionView {
  user: UserView;
  mfa_verified: boolean;
  /** Two-step verification is set up and this session hasn't passed it yet. */
  mfa_required: boolean;
  csrf_token?: string | null;
}

export interface FieldError {
  field: string;
  code: string;
}

/** The API's error envelope, reduced to what forms need. */
export interface ApiError {
  status: number;
  code: string;
  fields: FieldError[];
  requestId: string | null;
  /** `error.details` as sent, for codes that carry extra facts (e.g. `mfa_required`). */
  details?: Record<string, unknown>;
}

export type ApiResult<T> = { ok: true; status: number; data: T } | { ok: false; error: ApiError };
