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

/** `GET /admin/settings`. The SMTP password is never sent. */
export interface SettingsView {
  site: { name: string };
  sign_up: { mode: "open" | "invite_only"; email_code: boolean };
  email: EmailSettingsView;
}

export interface EmailSettingsView {
  /** `admin`: saved in the portal. `environment`: the server's SMTP_* settings. */
  source: "admin" | "environment";
  host: string;
  port: number;
  security: "none" | "starttls" | "tls";
  username?: string | null;
  from: string;
  password_set: boolean;
  /** Plain SMTP (`none`) is allowed: only outside staging and production. */
  allow_insecure: boolean;
  updated_at?: string | null;
}

export interface TestEmailResult {
  delivered: boolean;
  to: string;
  reason?: "settings_unusable" | "send_failed" | null;
}

export interface TemplateSummary {
  key: string;
  locale: string;
  version: number;
  subject: string;
  published_at: string;
}

export interface TemplateVersion {
  version: number;
  subject: string;
  body_text: string;
  body_html: string;
  published_at: string;
  published_by_name?: string | null;
}

export interface TemplateDetail {
  key: string;
  locale: string;
  placeholders: string[];
  versions: TemplateVersion[];
}

export interface TemplatePreview {
  subject: string;
  body_text: string;
  body_html: string;
}

export interface LanguageView {
  code: string;
  english_name: string;
  native_name: string;
  enabled: boolean;
  is_default: boolean;
  account_count: number;
}

export const BRAND_COLOR_KEYS = [
  "primary_light",
  "primary_dark",
  "background_light",
  "card_light",
  "background_dark",
  "card_dark",
  "icon_tile",
  "icon_tile_dark",
  "icon_accent",
] as const;
export type BrandColorKey = (typeof BRAND_COLOR_KEYS)[number];

export interface BrandingView {
  /** What staff saved; null means the built-in colour. */
  colors: Record<BrandColorKey, string | null>;
  built_in: Record<BrandColorKey, string>;
  logo_light: string | null;
  logo_dark: string | null;
  app_icon: string | null;
  share_image: string | null;
  logo_max_bytes: number;
  share_max_bytes: number;
}

export type Localized = Record<string, string>;

export interface AdminModuleView {
  key: string;
  name: Localized;
  description: Localized;
  shipped: boolean;
  available: boolean;
  sort_order: number;
  tenant_count: number;
}

export interface BundleView {
  id: string;
  key: string;
  name: Localized;
  description: Localized;
  status: "active" | "archived";
  is_default: boolean;
  sort_order: number;
  modules: string[];
  tenant_count: number;
}

export interface TenantModulesView {
  tenant: { id: string; name: string; slug: string; status: string };
  bundles: { id: string; key: string; name: Localized; source: string; since: string }[];
  modules: { key: string; source: string; since: string }[];
  enabled: string[];
}

export interface ProviderView {
  id: string;
  kind: "azure_openai" | "azure_speech" | "openai" | "anthropic";
  name: string;
  endpoint: string;
  api_version: string | null;
  enabled: boolean;
  key_set: boolean;
  model_count: number;
  updated_at: string;
}

export interface ModelView {
  id: string;
  provider_id: string;
  provider_name: string;
  provider_enabled: boolean;
  deployment: string;
  name: string;
  enabled: boolean;
  is_default: boolean;
  input_price: string;
  output_price: string;
  max_output_tokens: number;
  sort_order: number;
  /** `chat`, `embedding`, `speech_to_text`, `text_to_speech` or `image`. */
  kind: string;
  /** Answers instead when this model is busy or unreachable. */
  fallback_model_id: string | null;
  /** Speaking models on Azure OpenAI and realtime models: the voice. */
  voice?: string | null;
  /** Realtime models: US dollars per million audio tokens heard and spoken. */
  audio_input_price?: string;
  audio_output_price?: string;
  usage: {
    calls: number;
    errors: number;
    input_tokens: number;
    output_tokens: number;
    cost_usd: string;
  };
}

export interface ModelTestResult {
  ok: boolean;
  reply: string;
  error: string | null;
  provider_code: string | null;
  input_tokens: number;
  output_tokens: number;
  latency_ms: number;
  cost_usd: string;
}

/** An agent template (`/admin/ai/agent-templates`). */
export interface AgentTemplateView {
  id: string;
  name: Record<string, string>;
  description: Record<string, string>;
  instructions: string;
  /** Null: the default model. */
  model_id?: string | null;
  model_name?: string | null;
  published: boolean;
  sort_order: number;
  agent_count: number;
  updated_at: string;
}

export interface KnowledgeSettings {
  /** Allowed kinds, from `txt`, `md`, `csv`, `pdf`, `docx`. */
  file_types: string[];
  max_file_mb: number;
  storage_mb_per_org: number;
}

export interface CreditSettings {
  credits_per_usd: string;
  starting_credits: string;
}

export interface AdminCreditEntry {
  id: string;
  kind: string;
  amount: string;
  balance_after: string;
  reason?: string | null;
  by_email?: string | null;
  created_at: string;
}

export interface TenantCredits {
  tenant_id: string;
  tenant_name: string;
  balance: string;
  used_last_30_days: string;
  entries: AdminCreditEntry[];
  total: number;
}

export interface PaymentProviderView {
  /** `stripe` or `sslcommerz`. */
  kind: string;
  sandbox: boolean;
  enabled: boolean;
  /** SSLCommerz: the store id. */
  account_id?: string | null;
  has_secret: boolean;
  has_webhook_secret: boolean;
  updated_at: string;
}

export interface CreditPack {
  id: string;
  credits: string;
  price: string;
  /** `BDT` or `USD`. */
  currency: string;
  active: boolean;
  sort_order: number;
}

export interface PaymentOrderView {
  id: string;
  tenant_id: string;
  tenant_name: string;
  provider: string;
  sandbox: boolean;
  credits: string;
  amount: string;
  currency: string;
  /** `pending`, `paid`, `failed` or `cancelled`. */
  status: string;
  failure?: string | null;
  by_email?: string | null;
  created_at: string;
  paid_at?: string | null;
}

export interface PaymentOrderPage {
  items: PaymentOrderView[];
  total: number;
}

/** Workflow limits (Admin Portal). */
export interface WorkflowSettings {
  max_steps: number;
  max_active_runs_per_org: number;
  max_runs_per_day_per_org: number;
  max_schedules_per_org: number;
}

export interface WorkflowTemplateStep {
  instruction: string;
  agent_template_id?: string | null;
}

export interface WorkflowTemplateView {
  id: string;
  name: Record<string, string>;
  description: Record<string, string>;
  steps: WorkflowTemplateStep[];
  published: boolean;
  sort_order: number;
  updated_at: string;
}

export interface ToolParam {
  name: string;
  type: "string" | "number" | "integer" | "boolean";
  description: string;
  required: boolean;
}

export interface ToolView {
  id: string;
  key: string;
  /** `http`, or a built-in Google tool with a fixed address. */
  kind: string;
  name: Record<string, string>;
  summary: Record<string, string>;
  description: string;
  method: "GET" | "POST";
  url_template: string;
  parameters: ToolParam[];
  secret_header: string | null;
  has_secret: boolean;
  enabled: boolean;
  /** A goal's task asks a person before each call. */
  requires_approval: boolean;
  sort_order: number;
  /** For a tool on an MCP server: its name there. */
  mcp_tool?: string | null;
  updated_at: string;
}

/** A tool an MCP server offers. */
export interface McpFound {
  name: string;
  description: string;
  /** The key it gets here. */
  key: string;
  added: boolean;
}

export interface CapabilityView {
  id: string;
  /** e.g. `content.write`; never changes. */
  key: string;
  name: Record<string, string>;
  description: Record<string, string>;
  tool_ids: string[];
  requires_approval: boolean;
  status: "active" | "archived";
  sort_order: number;
  /** Agents (current setups) offering it, across organizations. */
  agent_count: number;
  updated_at: string;
}

export interface ToolSettings {
  allowed_domains: string[];
  max_calls_per_answer: number;
  timeout_seconds: number;
  max_response_kb: number;
}

export interface GoogleClientPage {
  client_id: string;
  has_secret: boolean;
  enabled: boolean;
  /** People may sign in to the site with Google. */
  sign_in_enabled: boolean;
  redirect_uri: string;
  /** The second redirect address, for signing in. */
  sign_in_redirect_uri: string;
}

/** Platform monitoring (roadmap step 9, part B). Decimal amounts are strings. */
export interface PlatformTotals {
  runs: number;
  failed_runs: number;
  model_calls: number;
  model_errors: number;
  input_tokens: number;
  output_tokens: number;
  cost_usd: string;
  credits_used: string;
  credits_sold: string;
  active_organizations: number;
  tool_calls: number;
  tool_errors: number;
}

export interface PlatformSummary {
  days: number;
  totals: PlatformTotals;
  revenue: { currency: string; amount: string; orders: number }[];
  daily: {
    day: string;
    runs: number;
    failed_runs: number;
    cost_usd: string;
    credits_used: string;
  }[];
  models: {
    model_id: string;
    model_name: string;
    provider_name: string;
    calls: number;
    errors: number;
    input_tokens: number;
    output_tokens: number;
    cost_usd: string;
    avg_latency_ms: number;
  }[];
  tools: {
    tool_key: string;
    calls: number;
    errors: number;
    avg_latency_ms: number;
    top_error: string | null;
  }[];
  organizations: {
    tenant_id: string;
    name: string;
    model_calls: number;
    model_errors: number;
    credits_used: string;
    cost_usd: string;
  }[];
}

export type PlatformAlertKind = "model_errors_per_hour" | "tool_errors_per_hour" | "cost_per_day";

export interface PlatformAlertRule {
  kind: PlatformAlertKind;
  enabled: boolean;
  threshold: string;
  last_fired_at: string | null;
}

export interface PlatformAlerts {
  can_manage: boolean;
  rules: PlatformAlertRule[];
  events: {
    id: string;
    kind: PlatformAlertKind;
    value: string;
    threshold: string;
    recipients: number;
    created_at: string;
  }[];
}

export interface RoleSpec {
  name: string;
  role: string;
  goal: string;
  background: string;
  capability_keys: string[];
}

export interface DepartmentTemplateView {
  id: string;
  name: Record<string, string>;
  description: Record<string, string>;
  /** The first role leads. */
  roles: RoleSpec[];
  status: "active" | "archived";
  sort_order: number;
  version: number;
  /** Departments started from it, across organizations. */
  department_count: number;
  updated_at: string;
}

// ---------- AI workforce ----------

export interface WorkforceSettings {
  max_objectives_per_day_per_org: number;
  max_planning_per_org: number;
  max_parallel_tasks_per_org: number;
}

export interface WorkforceRuntime {
  objectives_by_status: Record<string, number>;
  tasks_by_state: Record<string, number>;
  failures_by_error: Record<string, number>;
  sessions_running: number;
  approvals_pending: number;
  avg_task_seconds: number;
  credits_30d: number;
  top_orgs: {
    tenant_id: string;
    name: string;
    objectives: number;
    tasks: number;
    credits: number;
  }[];
}

export interface MemoryUsage {
  tenant_id: string;
  tenant_name: string;
  memories: number;
  agents: number;
  chars: number;
}

/** One help question and answer, by language code. */
export interface FaqItem {
  question: Localized;
  answer: Localized;
}

/** The customer help page's content. */
export interface HelpSettings {
  faq: FaqItem[];
  chat_key?: string | null;
  contact_email?: string | null;
}

/** A message from the customer contact form. */
export interface SupportRequest {
  id: string;
  user_id?: string | null;
  name: string;
  email: string;
  topic: string;
  message: string;
  status: "open" | "handled";
  handled_by_name?: string | null;
  handled_at?: string | null;
  created_at: string;
}

/** New accounts in a period and how far they got (UX phase L). */
export interface GrowthFunnel {
  days: number;
  signed_up: number;
  verified: number;
  in_organization: number;
  has_team: number;
  first_goal: number;
  first_result: number;
  came_back: number;
  median_minutes_to_first_result?: number | null;
}

/** A market's data source (Admin → Markets). */
export interface MarketSourceView {
  market: string;
  kind: "dse_site" | "finnhub";
  name: Record<string, string>;
  currency: string;
  enabled: boolean;
  key_set: boolean;
  practice_cash: string;
  updated_at: string;
}

export interface MarketSourceTest {
  ok: boolean;
  prices: number;
  sample?: string | null;
  error?: string | null;
}

/** A social media app (Meta, LinkedIn, X, TikTok); the secret is never returned. */
export interface SocialAppView {
  provider: string;
  app_id: string;
  has_secret: boolean;
  enabled: boolean;
}

export interface SocialAppPage {
  apps: SocialAppView[];
  meta_redirect_uri: string;
  /** For messages: the callback address and its verify token. */
  meta_webhook_url: string;
  linkedin_redirect_uri: string;
  x_redirect_uri: string;
  youtube_redirect_uri: string;
  tiktok_redirect_uri: string;
  meta_verify_token: string | null;
}
