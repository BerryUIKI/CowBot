// Types the desktop uses.
//
// API-shaped types come from `./generated`, which `scripts/generate-types.sh`
// produces from the Rust definitions in `crates/cowbot-core` (ADR-0040). Do not
// hand-write a type a Tauri command returns: annotate the Rust type with
// `ts(export)` and regenerate instead.
//
// Below the re-export block are the types that exist only in the desktop: view
// state, the composer's command surface, and the presentation helpers.

import type {
  AgentProfile,
  ApprovalLevel,
  AssignmentStatus,
  CacheUsageSummary,
  Channel,
  ChannelParticipant,
  CommandTarget,
  ConversationSettings,
  IntegrationKind,
  MemoryEntry,
  MemoryKind,
  MemoryStatus,
  Note,
  PromptKind,
  PromptPlan,
  Role,
  RuleDecision,
  SessionStatus,
  TaskWorktree,
  TokenSource,
  ToolCallRecord,
  Workspace,
  RoutingMode,
  TaskSource,
} from "./generated/index";
export type { PrecheckOutcome } from "./generated/index";
import { t, type TranslationKey } from "./i18n/catalog";






export type {
  AgentId,
  AgentProfile,
  AgentTemplate,
  Approval,
  ApprovalId,
  ApprovalLevel,
  ApprovalStatus,
  Assignment,
  AssignmentBudgets,
  AssignmentEvent,
  AssignmentEventKind,
  AssignmentId,
  AssignmentMode,
  AssignmentOrigin,
  AssignmentOutcome,
  AssignmentRequester,
  AssignmentStatus,
  AuditEvent,
  AuditSource,
  Automation,
  AutomationEventKind,
  AutomationEventTrigger,
  AutomationId,
  AutomationPrecheck,
  AutomationRun,
  AutomationRunId,
  AutomationRunOutcome,
  AutomationRunTrigger,
  AutomationSchedule,
  AutomationSchedulePreset,
  BypassCritical,
  CacheUsageSummary,
  Channel,
  ChannelId,
  NewAutomation,
  AutomationUpdate,
  PresetFields,
  ChannelKind,
  ChannelMessage,
  ChannelParticipant,
  CommandArg,
  CommandSpec,
  CommandTarget,
  CompactionOutcome,
  ContextEntry,
  ExternalBotImportResult,
  ExternalBotItemKind,
  ExternalBotPlan,
  ExternalBotPlanItem,
  ExternalBotReason,
  ExternalBotReconnectItem,
  ContextEntryKind,
  ContextEventKind,
  ContextProjection,
  ContextRole,
  ContextToolCall,
  ConversationMode,
  ConversationParticipantContext,
  ConversationSettings,
  ConversationSettingsUpdate,
  ConversationTurn,
  LlmCallKind,
  LlmPromptSnapshot,
  MemoryEntry,
  MemoryKind,
  MemoryScope,
  MemorySettings,
  MemorySource,
  MemoryStatus,
  Note,
  PermissionRule,
  PromptKind,
  PromptMemory,
  PromptMessage,
  PromptPlan,
  PromptRole,
  PromptSlot,
  PromptSlotName,
  PromptSnapshotDetail,
  PromptSnapshotSettings,
  PromptSnapshotSummary,
  PromptTool,
  RecallCandidate,
  RecallPreview,
  RecallSkipReason,
  ReplyMode,
  Role,
  RouteSource,
  RoutingMode,
  RuleDecision,
  RuleSource,
  Run,
  RunId,
  RunStatus,
  Sender,
  SessionFlags,
  SessionRead,
  SessionStatus,
  SnapshotMessage,
  SnapshotToolCall,
  Task,
  TaskId,
  TaskSource,
  TaskTemplate,
  TaskWorktree,
  TaskWorktreeDiff,
  TemplateDocument,
  TemplateKind,
  TokenSource,
  ToolCallRecord,
  ToolDefinition,
  TurnId,
  Workspace,
  WorkspaceId,
  WorkspacePolicy,
  WorktreeStatus,
  PendingApproval,
  ToolResult,
  TurnEvent,
  IntegrationKind,
  TurnTarget,
  UsageDay,
  UsageGroupBy,
  UsageGroupRow,
  UsageRange,
  UsageReport,
  UsageTotals,
} from "./generated/index";

type UsageTotals = import("./generated/index").UsageTotals;
type UsageReport = import("./generated/index").UsageReport;

// Values that the generated surface does not carry: the desktop owns them.
//
// A few view types share a name with a core type the desktop also imports (the
// meter's `ConversationContext`, the composer's `CommandArgKind`), so they are
// declared locally rather than re-exported.
export type ContextUsageState = "neutral" | "warning" | "danger" | "full" | "unknown";
export type CommandArgKind = "text" | "participant" | "choice";

export interface ClientUser {
  id: string;
  name: string;
  email: string;
  /** A `data:` URL, or empty. The backend normalises it before storing. */
  avatar: string;
}

/** One workspace the sidebar switcher can open. */
export interface WorkspaceChoice {
  /** A local database name, or a server workspace id. */
  id: string;
  name: string;
  /** The caller's role, on a server workspace only. */
  role: Role | null;
  active: boolean;
  /** Which switch command to call. */
  kind: "local" | "server";
  /**
   * Whether a window on this device already has the profile open (ADR-0089).
   *
   * A local profile only: opening one that is already open focuses its window
   * rather than opening a second one over the same database.
   */
  open?: boolean;
}

export interface ClientSession {
  user: ClientUser;
  workspace: Workspace;
  /**
   * What this account may do in `workspace`.
   *
   * A local workspace has one person at `owner`, so this is a real answer in
   * both modes. It decides whether the member panel renders at all.
   */
  role: Role;
  /**
   * The roles `role` may hand out, strongest first.
   *
   * Comes from the server rather than being derived here: the picker offers
   * exactly what the routes would accept.
   */
  grantable_roles: Role[];
}

export const approvalModes: ApprovalMode[] = [
  {
    value: "safe_auto",
    labelKey: "approval.auto",
    descriptionKey: "approval.autoDescription",
  },
  {
    value: "ask",
    labelKey: "approval.manual",
    descriptionKey: "approval.manualDescription",
  },
  {
    value: "accept_edits",
    labelKey: "approval.acceptEdits",
    descriptionKey: "approval.acceptEditsDescription",
  },
  {
    value: "plan_only",
    labelKey: "approval.plan",
    descriptionKey: "approval.planDescription",
  },
  {
    value: "trusted",
    labelKey: "approval.bypass",
    descriptionKey: "approval.bypassDescription",
  },
];

export type TaskStatus =
  | "pending"
  | "in_progress"
  | "cancelled"
  | { completed: { output: string } }
  | { failed: { error: string } };

export function isActiveOverviewStatus(status: TaskOverviewStatus): boolean {
  return status !== "completed" && status !== "failed" && status !== "cancelled";
}

/**
 * Whether a task source is a turn rather than a work item.
 *
 * Mirrors `TaskSource::is_turn` in `cowbot-core`, which is a positive list: a
 * delegated task is work the user asked for, one step removed, so it stays
 * visible with their own tasks (ADR-0086).
 */
export function isTurnSource(source: TaskSource): boolean {
  return (
    source === "channel_turn" ||
    source === "conversation_turn" ||
    source === "side_question" ||
    source === "conversation_worktree"
  );
}

export interface ConversationParticipantView {
  agent_id: string;
  agent_name: string;
  system_tokens: number;
  tool_tokens: number;
  history_tokens: number;
  latest_tokens: number;
  total_tokens: number;
  memory_tokens: number;
  active_entries: number;
  excluded_entries: number;
  percent_used: number | null;
  state: ContextUsageState;
  cache_last_run: CacheUsageSummary;
  cache_conversation: CacheUsageSummary;
}

export interface ConversationContext {
  channel_id: string;
  agent_id: string;
  model: string;
  provider_id: string | null;
  /// Display name of the provider, when one supplies the model.
  provider_name: string | null;
  /// Whether this conversation follows the default model (ADR-0049).
  model_follows_default: boolean;
  system_tokens: number;
  tool_tokens: number;
  history_tokens: number;
  latest_tokens: number;
  total_tokens: number;
  active_entries: number;
  excluded_entries: number;
  token_source: TokenSource;
  token_counter: string | null;
  memory_tokens: number;
  context_window: number | null;
  max_output_tokens: number | null;
  usable_tokens: number | null;
  percent_used: number | null;
  state: ContextUsageState;
  auto_compact: boolean;
  compact_threshold: number;
  router_enabled: boolean;
  /// How an unmentioned group message picks its responder (ADR-0042).
  routing_mode: RoutingMode;
  /// Participants kept in the roster but never selected.
  muted_participants: string[];
  /// Whether group replies are stripped of speaker labels and cross-talk.
  reply_cleanup: boolean;
  default_responder: string | null;
  /// Whether this conversation's turns run in its project worktree (ADR-0092).
  worktree_enabled: boolean;
  worktree_project_id: string | null;
  worktree_task_id: string | null;
  /// Current worktree record, when a checkout was requested or prepared.
  worktree: TaskWorktree | null;
  cache_last_turn: CacheUsageSummary;
  cache_conversation: CacheUsageSummary;
  participants: ConversationParticipantView[];
}

export interface ContextPreview {
  kind: PromptKind;
  channel_id: string | null;
  run_id: string | null;
  task_id: string | null;
  agent_id: string;
  agent_name: string;
  title: string;
  plan: PromptPlan;
  request_tokens: number;
  context_window: number | null;
  max_output_tokens: number | null;
  usable_tokens: number | null;
  percent_used: number | null;
  state: ContextUsageState;
  over_budget: boolean;
}

export interface MemoryNotes {
  workspace: Note | null;
  conversation: Note | null;
}

export interface NoteSave {
  note: Note;
  redacted: boolean;
}

export interface MemorySave {
  entry: MemoryEntry;
  redacted: boolean;
}

export interface MemorySettingsUpdate {
  extractionEnabled?: boolean;
  recallEnabled?: boolean;
  notesBudgetTokens?: number;
  recallBudgetTokens?: number;
}

export interface MemoryFilter {
  status?: MemoryStatus;
  agentId?: string;
  channelId?: string;
}

export interface MemoryEntryUpdate {
  content?: string;
  kind?: MemoryKind;
  pinned?: boolean;
}

export interface RecalledMemory {
  block: string;
  entry_ids: string[];
  tokens: number;
}

export interface ConversationSummary {
  channel: Channel;
  settings: ConversationSettings;
  participants: AgentProfile[];
}

export interface CowEvent {
  id: string;
  timestamp: string;
  payload: {
    type: string;
    payload?: unknown;
  };
}

export interface ApprovalMode {
  value: ApprovalLevel;
  labelKey: TranslationKey;
  descriptionKey: TranslationKey;
}

export interface ToolCallDetail {
  name: string;
  arguments: unknown;
}

export interface ApprovalRisk {
  risk: string;
  reason: string;
  rule?: ApprovalRuleMatch | null;
}

export interface ApprovalRuleMatch {
  rule_id: string;
  description: string;
  decision: RuleDecision;
}

export interface SessionDecisionEntry {
  key: string;
  decision: "approved" | "rejected" | "unknown";
}

export type ProviderProtocol = "openai" | "anthropic" | "openai-responses";

export interface ModelMetadata {
  context_window?: number;
  max_output_tokens?: number;
  /// Prices are device configuration, used only to derive a usage cost. Each
  /// is a string so an untouched field stays blank instead of reading as 0.
  input_per_million?: string;
  output_per_million?: string;
  cache_read_per_million?: string;
  cache_write_per_million?: string;
  pricing_currency?: string;
}

/// A row of the usage view: tokens plus the cost this device derives for them.
export interface UsageCostRow {
  id: string | null;
  label: string | null;
  totals: UsageTotals;
  cost: number | null;
}

export interface UsageCosts {
  rows: UsageCostRow[];
  total: number;
  priced: boolean;
  currency: string | null;
  unpriced_models: string[];
}

export interface UsageView {
  report: UsageReport;
  costs: UsageCosts;
}

export interface ModelProvider {
  id: string;
  name: string;
  protocol: ProviderProtocol;
  base_url: string;
  models: string[];
  model: string;
  model_metadata: Record<string, ModelMetadata>;
  has_api_key: boolean;
  active: boolean;
  /** Created by CowBot from the signed-in official account (ADR-0079). */
  official: boolean;
}

export interface ModelSettings {
  providers: ModelProvider[];
  active_provider_id: string | null;
  active_label: string;
  config_path: string;
}

/**
 * What Settings → Models knows about the official account (ADR-0079).
 *
 * The session and the key stay in the backend: this reports only which of the
 * three states the card is in, and who is signed in.
 */
export interface OfficialStatus {
  signed_in: boolean;
  username: string | null;
  /** The provider CowBot created, when one exists (signed in or key-only). */
  provider_id: string | null;
  /** Where the account lives, for the "manage" link. */
  account_url: string;
}

/**
 * The official API's prepaid wallet (ADR-0079).
 *
 * A different account from a customer-deployed server's credits (ADR-0077), so
 * the two are labelled apart wherever they appear.
 */
export interface OfficialCredit {
  balance_usd: number;
  reserved_usd: number;
  available_usd: number;
  /** The gateway's verdict, which also folds in any quota ceiling. */
  can_call: boolean;
  redeem_enabled: boolean;
  entries: OfficialLedgerEntry[];
}

/** One movement of the official wallet. */
export interface OfficialLedgerEntry {
  amount_usd: number;
  /** `manual`, `redeem`, `adjust`, or `crypto`. */
  kind: string;
  note: string | null;
  /** RFC 3339. */
  created_at: string;
}

export interface OnboardingState {
  completed: boolean;
  /** Absolute path of the workspace database the app opened. */
  database: string;
  /** Folder that holds workspace databases. */
  databaseDir: string;
}

/** What the desktop needs before it can open the workspace database. */
export type StartupStatus =
  | { state: "ready" }
  /**
   * A pending upgrade the automatic path could not prepare.
   *
   * Upgrades run at launch behind a backup (ADR-0082); this state reaches the
   * screen only when that backup failed, and `error` says why.
   */
  | {
      state: "upgrade";
      current: number;
      target: number;
      database: string;
      /** File that receives a backup before the upgrade runs. */
      backup: string;
      /** Why the automatic backup-then-upgrade could not run. */
      error?: string;
    }
  | {
      state: "newer";
      current: number;
      target: number;
      database: string;
      /** Copies this build can open, newest first. */
      backups: string[];
      /** Where the refused database moves if the user starts fresh. */
      replaced: string;
    }
  | {
      state: "failed";
      message: string;
      database: string;
      backups: string[];
      replaced: string | null;
    }
  /**
   * The device opens a server workspace and the server could not be reached.
   *
   * The local database was never inspected, so there is no upgrade or recovery
   * to offer: the choice is to retry or switch back to the local workspace.
   */
  | {
      state: "serverUnavailable";
      message: string;
      baseUrl: string;
    };

export type StartupAction =
  | { kind: "upgradeWithBackup" }
  | { kind: "restore"; backup: string }
  | { kind: "fresh" }
  | { kind: "retry" }
  | { kind: "goLocal" };

export interface WorkspaceSummary {
  database: string;
  name: string;
  active: boolean;
  available: boolean;
}

/**
 * Where this device's data comes from, as Settings → Workspace shows it.
 *
 * The session token is never part of this: the view learns only which account
 * and workspace are connected.
 */
export interface ServerSettings {
  /** `local` or `server`: which backend the app opened. */
  mode: "local" | "server";
  base_url: string | null;
  email: string | null;
  workspace_id: string | null;
  workspace_name: string | null;
  /** The account's wallet, read from the live connection (ADR-0077). */
  credit: CreditView | null;
}

/** The account's prepaid wallet (ADR-0077). */
export interface CreditView {
  balance_usd: number;
  reserved_usd: number;
  available_usd: number;
  can_call: boolean;
}

/** One movement of credit. */
export interface LedgerEntryView {
  id: string;
  amount_usd: number;
  /** `signup`, `redeem`, `manual`, `usage`, or `adjust`. */
  kind: string;
  note: string | null;
  created_at: string;
}

/** A wallet plus a page of its ledger. */
export interface CreditStatement {
  credit: CreditView;
  total: number;
  entries: LedgerEntryView[];
}

/** One workspace the signed-in server account can enter. */
export interface ServerWorkspace {
  id: string;
  name: string;
  role: Role;
}

/** What a sign-in reachable without saving the configuration reports. */
export interface ServerProbe {
  workspaces: ServerWorkspace[];
}

/** One member of the open workspace. */
export interface MemberView {
  user_id: string;
  name: string;
  email: string;
  role: Role;
  /**
   * Whether this account may change or remove them.
   *
   * The server weighs the caller's role against this one. A `true` can still be
   * refused — the last owner may not be demoted — and that message is shown
   * rather than predicted here.
   */
  manageable: boolean;
}

/**
 * An invitation nobody has redeemed yet.
 *
 * The token is not part of it: the server keeps only a hash, so a listed
 * invitation cannot be handed to anyone. Only {@link InviteGrant} carries one.
 */
export interface InviteView {
  id: string;
  role: Role;
  expires_at: string;
}

/** A freshly minted invitation, with the only copy of its token. */
export interface InviteGrant extends InviteView {
  token: string;
}

export interface Project {
  id: string;
  name: string;
  path: string;
  current_branch: string | null;
  available: boolean;
  worktree_shared_dirs: string[];
  worktree_setup: string | null;
  worktree_archive: string | null;
}

export interface ProjectBranches {
  current: string | null;
  branches: string[];
}

export type TaskOverviewStatus =
  | "running"
  | "needs_input"
  | "waiting"
  | "resume"
  | "queued"
  | "completed"
  | "failed"
  | "cancelled";

export interface TaskOverviewProgress {
  completed: number;
  total: number;
}

export interface TaskOverviewAssignment {
  id: string;
  assignee: string;
  status: AssignmentStatus;
  detail: string | null;
  /** The question a `needs_input` assignment is parked on (ADR-0086). */
  question: string | null;
}

export interface TaskOverviewEntry {
  run_id: string;
  title: string;
  channel_id: string | null;
  status: TaskOverviewStatus;
  progress: TaskOverviewProgress;
  assignments: TaskOverviewAssignment[];
  worktree: TaskWorktree | null;
  latest_tool_call: ToolCallRecord | null;
  started_at: string;
  updated_at: string;
}

/** One sidebar session's derived status plus its unread and mute state (ADR-0093). */
export interface SessionStatusView {
  channel_id: string;
  status: SessionStatus;
  unread: boolean;
  muted: boolean;
  updated_at: string;
}

/** A partial live update emitted as `cowbot-session-status` (ADR-0093). */
export interface SessionStatusEvent {
  channel_id: string;
  status?: SessionStatus;
  unread?: boolean;
  muted?: boolean;
}

export interface AppInfo {
  version: string;
  autoCheckUpdates: boolean;
  /** Schema version of the workspace database this build provides. */
  databaseSchema: number;
  /** `local` or `server`: which backend this device opened. */
  backend: "local" | "server";
}

/** Light, dark, or follow the operating system. */
export type SkinMode = "light" | "dark" | "system";

import type { CustomSkin } from "./customSkin";

/** A custom skin, as the desktop backend stores it. */
export type { CustomSkin };

/** The saved interface skin, as the desktop backend reports it. */
export interface AppearanceView {
  mode: SkinMode;
  active_skin: string;
  custom_skins: CustomSkin[];
}

export interface CommandArgInfo {
  placeholder: string;
  required: boolean;
  kind: CommandArgKind;
  choices: string[];
}

export interface CommandInfo {
  name: string;
  aliases: string[];
  usage: string;
  summary: string;
  target: CommandTarget;
  args: CommandArgInfo[];
}

/// The face the desktop uses of a conversation participant.
///
/// The Tauri command returns `ChannelParticipant`, whose ids are branded
/// newtypes; the desktop needs them as strings, so this is the alias it has
/// always used. Regenerating does not change it.
export type ConversationParticipant = ChannelParticipant;

export type CommandParseResult =
  | { kind: "not_a_command" }
  | { kind: "invocation"; name: string; args: string[]; raw_args: string }
  | { kind: "unknown"; name: string }
  | { kind: "missing_argument"; name: string; usage: string };

/**
 * One `/btw` answer. It is deliberately not a {@link ChannelMessage}: nothing
 * was posted, so the panel that shows it is the only place it exists.
 */
export interface SideAnswer {
  agent_id: string;
  agent_name: string;
  content: string;
  model: string;
  call_id: string;
}

const taskStatusLabels: Record<
  "pending" | "in_progress" | "completed" | "failed" | "cancelled",
  TranslationKey
> = {
  pending: "taskStatus.pending",
  in_progress: "taskStatus.inProgress",
  completed: "taskStatus.completed",
  failed: "taskStatus.failed",
  cancelled: "taskStatus.cancelled",
};

export function taskStatusKind(
  status: TaskStatus,
): "pending" | "in_progress" | "completed" | "failed" | "cancelled" {
  if (typeof status === "string") return status;
  return "completed" in status ? "completed" : "failed";
}

export function taskStatusLabel(status: TaskStatus): string {
  return t(taskStatusLabels[taskStatusKind(status)]);
}

export function approvalLevelLabel(level: ApprovalLevel): string {
  switch (level) {
    case "ask":
      return t("approval.manual");
    case "accept_edits":
      return t("approval.acceptEdits");
    case "safe_auto":
      return t("approval.auto");
    case "plan_only":
      return t("approval.plan");
    case "trusted":
      return t("approval.bypass");
  }
}

/** An IM integration as the server returns it (ADR-0056). */
export interface IntegrationView {
  id: string;
  workspace_id: string;
  kind: IntegrationKind;
  label: string;
  created_at: string;
  revoked_at: string | null;
  /** Whether this client's backend can actually run the kind. */
  supported: boolean;
  binding_count: number;
}

/** One person allowed to ask through a binding (ADR-0091). */
export interface AskerView {
  user_id: string;
  name: string;
  /** True for the workspace owner, who is always allowed. */
  owner: boolean;
}

/** One platform conversation feeding a CowBot channel. */
export interface BindingView {
  integration_id: string;
  external_id: string;
  channel_id: string;
  agent_id: string | null;
  /** What the adapter said on bind; absent on a list. */
  health?: { status: string; detail: string | null } | null;
  /** The workspace owner first, then the named askers (ADR-0091). */
  askers: AskerView[];
}
