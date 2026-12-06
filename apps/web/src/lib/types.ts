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
  updated_at: string;
  can_manage: boolean;
  can_chat: boolean;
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
