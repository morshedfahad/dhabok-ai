/**
 * Shapes returned by the Rust API (see apps/api/openapi.json). Only the
 * fields the web app reads are listed. Shapes both apps use live in
 * `@dhabok/ui/types`.
 */

export type { ApiError, ApiResult, FieldError, SessionView, UserView } from "@dhabok/ui/types";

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

/** A role that can be given in an invitation (`GET /api/v1/roles`). */
export interface AssignableRole {
  key: string;
  kind: string;
  scope_level: string;
  permissions: string[];
}

/** One entry of an organization's menu, built by the API. */
export interface NavEntry {
  key: string;
}

export interface BundleRef {
  key: string;
  name: Record<string, string>;
}

export interface TenantModules {
  bundles: BundleRef[];
  modules: {
    key: string;
    name: Record<string, string>;
    description: Record<string, string>;
    enabled: boolean;
    bundles: BundleRef[];
    direct: boolean;
  }[];
}

/** A model members can choose for an agent. */
export interface ModelChoice {
  id: string;
  name: string;
  is_default: boolean;
}

/** A starting point published by the platform. */
export interface TemplateChoice {
  id: string;
  name: Record<string, string>;
  description: Record<string, string>;
  instructions: string;
  model_id?: string | null;
}

export interface AgentOptions {
  models: ModelChoice[];
  templates: TemplateChoice[];
  /** The organization has the knowledge module. */
  knowledge: boolean;
  /** Switched-on tools (empty without the tools module). */
  tools: ToolChoice[];
  /** Active capabilities agents may offer (the platform's and the organization's own). */
  capabilities: CapabilityChoice[];
}

/** Something an agent can do, such as `content.write`. */
export interface CapabilityChoice {
  key: string;
  name: Record<string, string>;
  description: Record<string, string>;
  /** Every use waits for a person's approval. */
  requires_approval: boolean;
}

/** Who an agent is: free text, used to match work to agents. */
export interface AgentProfile {
  role: string;
  goal: string;
  background: string;
  capability_keys: string[];
}

/** A web tool an agent may call. */
export interface ToolChoice {
  id: string;
  name: Record<string, string>;
  summary: Record<string, string>;
}

/** A tool a reply or a step used. */
export interface ToolUsed {
  key: string;
  name: Record<string, string>;
  status: "ok" | "error";
}

export interface AgentView {
  id: string;
  workspace_id: string;
  name: string;
  description: string;
  version: number;
  instructions: string;
  /** Null: the platform's default model. */
  model_id?: string | null;
  model_name?: string | null;
  model_unavailable: boolean;
  /** Answers from the workspace's documents. */
  use_knowledge: boolean;
  /** Tools it may call. */
  tool_ids: string[];
  role: string;
  goal: string;
  background: string;
  capability_keys: string[];
  /** `permanent` (reusable) or `temporary` (set up for one objective). */
  kind: "permanent" | "temporary";
  updated_at: string;
  can_manage: boolean;
  can_chat: boolean;
  /** `paused`: its steps wait; `stopped`: no new work. */
  run_state: "active" | "paused" | "stopped";
  /** Credits it may use per calendar month (UTC); null: no limit. */
  monthly_limit?: number | null;
  /** Credits used this month. */
  month_spent: number;
}

/** One comment on a goal's step. */
export interface TaskComment {
  id: string;
  /** `system`: a control action (step moved). */
  author: "person" | "system";
  author_name?: string | null;
  body: string;
  created_at: string;
}

export interface TaskComments {
  can_comment: boolean;
  comments: TaskComment[];
}

export interface AgentList {
  can_manage: boolean;
  agents: AgentView[];
}

export interface AgentVersionView {
  version: number;
  instructions: string;
  model_id?: string | null;
  model_name?: string | null;
  use_knowledge: boolean;
  tool_ids: string[];
  role: string;
  goal: string;
  background: string;
  capability_keys: string[];
  restored_from?: number | null;
  created_by_name?: string | null;
  created_at: string;
}

export interface ConversationView {
  id: string;
  title: string;
  updated_at: string;
}

export interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  content: string;
  agent_version?: number | null;
  /** Replies that failed: a short code. */
  error?: string | null;
  /** Replies from knowledge: the passages it was given, numbered as cited. */
  sources?: ChatSource[];
  /** Replies: the tools it used. */
  tools_used?: ToolUsed[];
  created_at: string;
}

export interface ChatSource {
  n: number;
  document_id: string;
  document_name: string;
  excerpt: string;
}

export interface KnowledgeRules {
  /** Allowed kinds: `txt`, `md`, `csv`, `pdf`, `docx`. */
  file_types: string[];
  max_file_mb: number;
  storage_mb_per_org: number;
}

export interface KnowledgeDocument {
  id: string;
  name: string;
  file_type: string;
  size_bytes: number;
  passage_count: number;
  uploaded_by_name?: string | null;
  created_at: string;
  /** Can be found by meaning (only while meaning search is on). */
  meaning_ready: boolean;
}

export interface KnowledgeList {
  documents: KnowledgeDocument[];
  can_manage: boolean;
  /** What the whole organization stores now. */
  used_bytes: number;
  rules: KnowledgeRules;
  /** Documents are also found by meaning, not only by their words. */
  meaning_search: boolean;
}

export interface ConversationDetail {
  id: string;
  agent_id: string;
  title: string;
  messages: ChatMessage[];
}

export interface CreditEntryView {
  id: string;
  /** `starting`, `grant`, `adjustment`, `usage` or `purchase`. */
  kind: string;
  /** Decimal string; negative uses credits. */
  amount: string;
  balance_after: string;
  reason?: string | null;
  user_name?: string | null;
  created_at: string;
}

export interface CreditSummary {
  balance: string;
  used_last_30_days: string;
  entries: CreditEntryView[];
  total: number;
}

export interface PackChoice {
  id: string;
  credits: string;
  price: string;
  /** `BDT` or `USD`. */
  currency: string;
}

export interface ProviderChoice {
  /** `stripe` or `sslcommerz`. */
  kind: string;
  /** Test payments only. */
  sandbox: boolean;
}

export interface PurchaseOptions {
  can_buy: boolean;
  packs: PackChoice[];
  providers: ProviderChoice[];
}

export interface PaymentOrder {
  id: string;
  provider: string;
  sandbox: boolean;
  credits: string;
  amount: string;
  currency: string;
  /** `pending`, `paid`, `failed` or `cancelled`. */
  status: string;
  failure?: string | null;
  created_at: string;
  paid_at?: string | null;
}

export interface StartedPurchase {
  order: PaymentOrder;
  redirect_url: string;
}

export interface WorkflowRules {
  max_steps: number;
  max_active_runs_per_org: number;
  max_runs_per_day_per_org: number;
}

export interface WorkflowStepInput {
  agent_id: string;
  instruction: string;
}

export interface WorkflowStepView extends WorkflowStepInput {
  /** Null when the agent no longer exists. */
  agent_name?: string | null;
}

export interface WorkflowView {
  id: string;
  workspace_id: string;
  name: string;
  description: string;
  version: number;
  steps: WorkflowStepView[];
  updated_at: string;
  can_manage: boolean;
  can_run: boolean;
}

export interface WorkflowList {
  workflows: WorkflowView[];
  can_manage: boolean;
  rules: WorkflowRules;
}

export type RunStatus = "queued" | "running" | "succeeded" | "failed" | "cancelled";

export interface RunView {
  id: string;
  workflow_id: string;
  workflow_name: string;
  version: number;
  input: string;
  status: RunStatus;
  step_count: number;
  steps_done: number;
  output?: string | null;
  error_code?: string | null;
  started_by_name?: string | null;
  /** The schedule that started it, if any. */
  schedule_id?: string | null;
  created_at: string;
  finished_at?: string | null;
}

export interface RunStepView {
  position: number;
  agent_name: string;
  input: string;
  output: string;
  status: "succeeded" | "failed";
  error_code?: string | null;
  input_tokens: number;
  output_tokens: number;
  latency_ms: number;
  sources?: ChatSource[] | null;
  tools_used?: ToolUsed[];
  created_at: string;
}

export interface RunDetail {
  run: RunView;
  steps: RunStepView[];
  can_cancel: boolean;
}

export interface ScheduleView {
  id: string;
  workflow_id: string;
  input: string;
  frequency: "hourly" | "daily" | "weekly";
  minute: number;
  hour: number;
  /** 1 Monday … 7 Sunday. */
  weekday: number;
  timezone: string;
  enabled: boolean;
  next_run_at?: string | null;
  last_run_at?: string | null;
  last_run_id?: string | null;
  last_run_status?: RunStatus | null;
  last_error?: string | null;
  run_as_name?: string | null;
}

export interface ScheduleList {
  schedules: ScheduleView[];
  can_manage: boolean;
  max_schedules_per_org: number;
}

export interface WorkflowTemplateChoice {
  id: string;
  name: Record<string, string>;
  description: Record<string, string>;
  steps: {
    instruction: string;
    agent_template_id?: string | null;
    suggested_agent_id?: string | null;
  }[];
}

export interface GoogleConnection {
  google_email: string;
  status: "ok" | "needs_reconnect";
  connected_by_name?: string | null;
  created_at: string;
}

export interface ConnectionsPage {
  can_manage: boolean;
  google?: GoogleConnection | null;
  /** The platform has Google set up. */
  google_available: boolean;
}

/** Monitoring (roadmap step 9, part A). Decimal amounts are strings. */
export interface MonitoringTotals {
  runs: number;
  failed_runs: number;
  chat_replies: number;
  workflow_runs: number;
  input_tokens: number;
  output_tokens: number;
  credits_used: string;
  tool_calls: number;
  tool_errors: number;
}

export interface DayUsage {
  day: string;
  runs: number;
  failed_runs: number;
  credits_used: string;
}

export interface AgentUsage {
  agent_id: string | null;
  name: string | null;
  calls: number;
  failed_calls: number;
  input_tokens: number;
  output_tokens: number;
  credits_used: string;
}

export interface MonitoringSummary {
  days: number;
  totals: MonitoringTotals;
  daily: DayUsage[];
  agents: AgentUsage[];
  balance: string;
}

export interface RunSummary {
  kind: "chat" | "workflow";
  id: string;
  workspace_id: string | null;
  subject_id: string | null;
  subject_name: string | null;
  status: string;
  error_code: string | null;
  input_tokens: number;
  output_tokens: number;
  credits_used: string;
  duration_ms: number | null;
  tool_calls: number;
  created_at: string;
}

export interface RunList {
  items: RunSummary[];
  has_more: boolean;
}

export interface TraceStep {
  position: number;
  label: string;
  model_name: string | null;
  status: string;
  error_code: string | null;
  input_tokens: number;
  output_tokens: number;
  latency_ms: number;
  created_at: string;
}

export interface TraceToolCall {
  tool_key: string;
  status: string;
  error_code: string | null;
  http_status: number | null;
  latency_ms: number;
  response_bytes: number;
  created_at: string;
}

export interface RunTrace {
  run: RunSummary;
  steps: TraceStep[];
  tool_calls: TraceToolCall[];
}

export type AlertKind = "failures_per_hour" | "credits_per_day" | "low_balance";

export interface AlertRule {
  kind: AlertKind;
  enabled: boolean;
  threshold: string;
  last_fired_at: string | null;
}

export interface AlertEvent {
  id: string;
  kind: AlertKind;
  value: string;
  threshold: string;
  recipients: number;
  created_at: string;
}

export interface AlertsView {
  can_manage: boolean;
  rules: AlertRule[];
  events: AlertEvent[];
}

// ---------- AI workforce: objectives ----------

export type ObjectiveStatus =
  | "planning"
  | "awaiting_confirmation"
  | "confirmed"
  | "running"
  | "waiting"
  | "completed"
  | "failed"
  | "cancelled";

export interface ObjectiveView {
  id: string;
  workspace_id: string;
  goal: string;
  /** 1 suggest only · 2 plan, then confirm. */
  autonomy: number;
  status: ObjectiveStatus;
  plan_version: number;
  budget: number | null;
  spent: number;
  error_code: string | null;
  started_by: string | null;
  started_by_name: string | null;
  created_at: string;
  planned_at: string | null;
  confirmed_at: string | null;
  finished_at: string | null;
}

export interface ObjectiveList {
  objectives: ObjectiveView[];
  can_run: boolean;
}

export interface PlanNewAgent {
  name: string;
  role: string;
  goal: string;
  background: string;
  capabilities: string[];
}

export type PlanAgentChoice = { use: string } | { create: PlanNewAgent };

export interface PlanTask {
  key: string;
  title: string;
  instruction: string;
  agent: PlanAgentChoice;
  depends_on: string[];
  capabilities: string[];
  estimated_credits: number | null;
}

export interface PlanV1 {
  version: number;
  understanding: string;
  requirements: string[];
  tasks: PlanTask[];
  deliverables: string[];
  risks: string[];
}

export interface TaskView {
  id: string;
  plan_key: string;
  position: number;
  title: string;
  instruction: string;
  agent_id: string | null;
  agent_name: string | null;
  agent_version: number | null;
  agent_created: boolean;
  capability_keys: string[];
  estimated_credits: number | null;
  state: string;
  depends_on: string[];
  output: string | null;
  error_code: string | null;
}

export interface ApprovalView {
  id: string;
  task_id: string;
  tool_key: string;
  tool_name: Record<string, string>;
  arguments: unknown;
  status: "pending" | "approved" | "rejected" | "expired" | "cancelled";
  requested_at: string;
  expires_at: string;
  decided_by_name: string | null;
  decided_at: string | null;
}

export interface ObjectiveDetail {
  objective: ObjectiveView;
  plan: PlanV1 | null;
  issues: { at: string; problem: string }[];
  agents: { id: string; name: string }[];
  tasks: TaskView[];
  approvals: ApprovalView[];
  can_decide: boolean;
  can_run_again: boolean;
  can_confirm: boolean;
  needs_agent_manage: boolean;
  /** The plan proposes new team members: confirming says yes to them. */
  hires: boolean;
  can_cancel: boolean;
  can_replan: boolean;
  /** The conversation with the AI CEO after the goal, oldest first. */
  messages: ObjectiveMessage[];
}

export interface ObjectiveMessage {
  id: string;
  author: "person" | "ceo";
  body: string;
  author_name: string | null;
  plan_version: number | null;
  created_at: string;
}

export interface InboxItem {
  objective_id: string;
  goal: string;
  task_title: string;
  approval: ApprovalView;
  can_decide: boolean;
}

export interface ApprovalInbox {
  items: InboxItem[];
}

export interface GoalScheduleView {
  id: string;
  goal: string;
  autonomy: number;
  budget: number | null;
  frequency: "hourly" | "daily" | "weekly";
  minute: number;
  hour: number;
  weekday: number;
  timezone: string;
  enabled: boolean;
  next_run_at: string | null;
  last_run_at: string | null;
  last_objective_id: string | null;
  last_objective_status: ObjectiveStatus | null;
  last_error: string | null;
  run_as_name: string | null;
  can_change: boolean;
}

export interface GoalScheduleList {
  schedules: GoalScheduleView[];
  can_add: boolean;
  max_per_org: number;
}

// ---------- AI workforce: departments ----------

export interface RoleSpec {
  name: string;
  role: string;
  goal: string;
  background: string;
  capability_keys: string[];
}

export interface DepartmentTemplateChoice {
  id: string;
  name: Record<string, string>;
  description: Record<string, string>;
  /** The first role leads. */
  roles: RoleSpec[];
}

export interface DepartmentMember {
  agent_id: string;
  agent_name: string;
  agent_role: string;
  title: string;
  reports_to: string | null;
}

export interface DepartmentView {
  id: string;
  name: string;
  description: string;
  responsibilities: string;
  template_id: string | null;
  status: "active" | "archived";
  members: DepartmentMember[];
  tasks_done_30d: number;
  tasks_open: number;
  created_at: string;
}

export interface DepartmentList {
  departments: DepartmentView[];
  can_manage: boolean;
  can_build_team: boolean;
  max_per_workspace: number;
}

// ---------- AI workforce: artifacts and memory ----------

export interface ArtifactView {
  id: string;
  name: string;
  category: string;
  media_type: string;
  is_text: boolean;
  objective_id: string | null;
  task_id: string | null;
  agent_id: string | null;
  agent_name: string | null;
  current_version: number;
  size_bytes: number;
  status: "active" | "archived";
  created_by_name: string | null;
  created_at: string;
  updated_at: string;
}

export interface ArtifactVersionView {
  version: number;
  size_bytes: number;
  sha256: string;
  file_name: string | null;
  note: string;
  created_by_name: string | null;
  by_agent: boolean;
  created_at: string;
}

export interface ArtifactDetail {
  artifact: ArtifactView;
  /** Newest first. */
  versions: ArtifactVersionView[];
  text: string | null;
  can_manage: boolean;
  max_file_mb: number;
}

export interface ArtifactList {
  artifacts: ArtifactView[];
  can_manage: boolean;
  max_file_mb: number;
}

export interface MemoryView {
  id: string;
  content: string;
  source_task_id: string | null;
  importance: number;
  created_at: string;
}

export interface MemoryList {
  memories: MemoryView[];
  max_per_agent: number;
}

/** Two-step verification status of the signed-in account and session. */
export interface MfaStatusView {
  enrolled: boolean;
  session_verified: boolean;
  recovery_codes_left: number;
}

/** Shown once: add it to an authenticator app. */
export interface EnrollmentView {
  secret: string;
  otpauth_uri: string;
}

/** Shown once: each works once. */
export interface RecoveryCodesView {
  recovery_codes: string[];
}

/** A chat box for a business's website. */
export interface WidgetView {
  id: string;
  workspace_id: string;
  agent_id: string;
  agent_name: string;
  /** Goes in the embed code; not a secret. */
  public_key: string;
  name: string;
  greeting: string;
  allowed_origins: string[];
  daily_credit_cap: number;
  used_today: number;
  enabled: boolean;
  created_at: string;
}

export interface WidgetList {
  can_manage: boolean;
  widgets: WidgetView[];
}

export interface PublicWidget {
  name: string;
  greeting: string;
  allowed_origins: string[];
}

export interface VisitorSession {
  conversation_id: string;
  token: string;
}

export interface VisitorMessage {
  id: string;
  author: "visitor" | "agent" | "person";
  author_name?: string | null;
  body: string;
  error_code?: string | null;
  /** Answers to Facebook, Instagram or WhatsApp (inbox only). */
  delivery?: "pending" | "sending" | "sent" | "failed" | null;
  delivery_error?: string | null;
  created_at: string;
}

export interface VisitorThread {
  status: "open" | "needs_person" | "solved";
  with_person: boolean;
  messages: VisitorMessage[];
}

export interface VisitorInboxItem {
  id: string;
  /** Where it came from. */
  channel: "web" | "facebook" | "instagram" | "whatsapp";
  widget_id: string;
  widget_name: string;
  status: VisitorThread["status"];
  visitor_name?: string | null;
  visitor_contact?: string | null;
  taken_over_by_name?: string | null;
  preview: string;
  last_message_at: string;
}

export interface VisitorInbox {
  can_answer: boolean;
  conversations: VisitorInboxItem[];
}

export interface VisitorConversation {
  item: VisitorInboxItem;
  page_url?: string | null;
  mine: boolean;
  can_answer: boolean;
  messages: VisitorMessage[];
}

/** One help question and answer, by language code. */
export interface FaqItem {
  question: Record<string, string>;
  answer: Record<string, string>;
}

/** The help page's content (edited by Dhabok staff). */
export interface HelpSettings {
  faq: FaqItem[];
  chat_key?: string | null;
  contact_email?: string | null;
}

export type NotificationKind =
  | "plan_ready"
  | "goal_done"
  | "goal_failed"
  | "approval_waiting"
  | "visitor_waiting"
  | "price_alert";

export interface NotificationView {
  id: string;
  tenant_id: string;
  tenant_name: string;
  kind: NotificationKind;
  title: string;
  link: string;
  created_at: string;
  read_at?: string | null;
}

export interface NotificationList {
  unread: number;
  items: NotificationView[];
}

/** A market the organization can use (Markets module). */
export interface MarketView {
  market: string;
  name: Record<string, string>;
  currency: string;
  practice_cash: string;
}

export interface QuoteView {
  symbol: string;
  price: string;
  change_pct?: string | null;
  fetched_at: string;
}

export interface WatchItem {
  symbol: string;
  quote?: QuoteView | null;
}

export interface PriceAlertView {
  id: string;
  symbol: string;
  direction: "above" | "below";
  target: string;
  status: "active" | "fired";
  created_by_name?: string | null;
  created_at: string;
  fired_at?: string | null;
  fired_price?: string | null;
}

export interface PracticeHolding {
  symbol: string;
  quantity: number;
  average_price: string;
}

export interface PracticeTrade {
  id: string;
  symbol: string;
  side: "buy" | "sell";
  quantity: number;
  price: string;
  user_name?: string | null;
  created_at: string;
}

export interface PracticeView {
  market: string;
  currency: string;
  cash_start: string;
  cash: string;
  holdings: PracticeHolding[];
  trades: PracticeTrade[];
  started_at: string;
}

export interface MarketNews {
  headline: string;
  source: string;
  url: string;
  published_at: string;
}

export interface SymbolView {
  quote: QuoteView;
  news: MarketNews[];
}
