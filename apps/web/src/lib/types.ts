/**
 * Shapes returned by the Rust API (see apps/api/openapi.json). Only the
 * fields the web app reads are listed.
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
  csrf_token?: string | null;
}

export interface TenantView {
  id: string;
  name: string;
  slug: string;
  default_locale: string;
  my_roles: string[];
}

export interface WorkspaceView {
  id: string;
  name: string;
  slug: string;
  is_default: boolean;
}

export interface Binding {
  role: string;
  workspace_id?: string | null;
}

export interface MemberView {
  membership_id: string;
  user_id: string;
  email: string;
  display_name: string;
  status: string;
  roles: Binding[];
}

export interface InvitationView {
  id: string;
  email: string;
  role: string;
  workspace_id?: string | null;
  expires_at: string;
}

export interface TeamView {
  id: string;
  workspace_id: string;
  name: string;
  member_ids: string[];
}

export interface EventView {
  id: string;
  action: string;
  actor_user_id?: string | null;
  target_type: string;
  target_id?: string | null;
  workspace_id?: string | null;
  request_id?: string | null;
  created_at: string;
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
}

export type ApiResult<T> = { ok: true; status: number; data: T } | { ok: false; error: ApiError };
