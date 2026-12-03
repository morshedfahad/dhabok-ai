/**
 * Admin API shapes (see apps/api/openapi.json, tag `admin`). Only the fields
 * the admin app reads are listed.
 */

import type { UserView } from "@dhabok/ui/types";

export type { ApiError, ApiResult, SessionView, UserView } from "@dhabok/ui/types";

/** `GET /admin/me`: the signed-in staff member and what they may do. */
export interface StaffView {
  user: UserView;
  roles: string[];
  permissions: string[];
}

export interface MfaStatusView {
  enrolled: boolean;
  session_verified: boolean;
  recovery_codes_left: number;
}

export interface EnrollmentView {
  secret: string;
  otpauth_uri: string;
}

export interface RecoveryCodesView {
  recovery_codes: string[];
}

export interface AdminUserView {
  id: string;
  email: string;
  display_name: string;
  status: string;
  email_verified: boolean;
  mfa_enrolled: boolean;
  platform_roles: string[];
  created_at: string;
}

/** One account: the list fields plus these (the API sends them side by side). */
export interface AdminUserDetail extends AdminUserView {
  locale: string;
  memberships: { tenant_id: string; tenant_name: string; status: string }[];
  active_sessions: number;
}

export interface AdminTenantView {
  id: string;
  name: string;
  slug: string;
  status: string;
  member_count: number;
  workspace_count: number;
  created_at: string;
}

export interface Page<T> {
  items: T[];
  total: number;
}

export interface RoleView {
  key: string;
  kind: string;
  scope_level: string;
  permissions: string[];
}

export interface AuditEventView {
  id: string;
  actor_user_id?: string | null;
  actor_email?: string | null;
  actor_label: string;
  action: string;
  target_type?: string | null;
  target_id?: string | null;
  details: Record<string, unknown>;
  request_id?: string | null;
  created_at: string;
}
