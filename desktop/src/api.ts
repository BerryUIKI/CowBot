import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
  AgentProfile,
  AppInfo,
  AppearanceView,
  CustomSkin,
  SkinMode,
  Approval,
  ApprovalLevel,
  Assignment,
  Automation,
  AutomationId,
  AutomationRun,
  AutomationUpdate,
  NewAutomation,
  PresetFields,
  AssignmentEvent,
  AuditEvent,
  AskerView,
  BindingView,
  Channel,
  ChannelMessage,
  ClientSession,
  CommandInfo,
  CommandParseResult,
  SideAnswer,
  CompactionOutcome,
  ContextPreview,
  ConversationContext,
  ConversationSummary,
  ConversationTurn,
  CowEvent,
  ExternalBotImportResult,
  ExternalBotPlan,
  IntegrationView,
  InviteGrant,
  InviteView,
  MemberView,
  MemoryEntry,
  MemoryEntryUpdate,
  MemoryFilter,
  MemoryKind,
  MemoryNotes,
  MemorySave,
  MemorySettings,
  RecalledMemory,
  MemorySettingsUpdate,
  ModelMetadata,
  ModelSettings,
  OfficialStatus,
  OfficialCredit,
  UsageGroupBy,
  UsageRange,
  UsageView,
  NoteSave,
  RoutingMode,
  OnboardingState,
  PermissionRule,
  Project,
  ProjectBranches,
  StartupAction,
  StartupStatus,
  PromptSnapshotDetail,
  PromptSnapshotSettings,
  PromptSnapshotSummary,
  ProviderProtocol,
  Role,
  RuleDecision,
  Run,
  ServerProbe,
  ServerSettings,
  ServerWorkspace,
  CreditStatement,
  CreditView,
  SessionDecisionEntry,
  SessionFlags,
  SessionStatusView,
  SessionStatusEvent,
  Task,
  TaskOverviewEntry,
  TaskWorktree,
  TaskWorktreeDiff,
  TemplateDocument,
  ToolCallRecord,
  ToolDefinition,
  WorkspacePolicy,
  WorkspaceChoice,
  WorkspaceSummary,
} from "./types";

export function getSession(): Promise<ClientSession> {
  return invoke<ClientSession>("get_session");
}

/**
 * Change the account's own name, email, and avatar.
 *
 * `avatar` is omitted to keep the current picture; an empty string removes it.
 */
export function updateUserProfile(
  name: string,
  email: string,
  avatar?: string,
): Promise<ClientSession> {
  return invoke<ClientSession>("update_user_profile", { name, email, avatar });
}

export function listChannels(): Promise<Channel[]> {
  return invoke<Channel[]>("list_channels");
}

export function ensureAgentChannels(): Promise<Channel[]> {
  return invoke<Channel[]>("ensure_agent_channels");
}

export function createChannel(name: string, topic: string): Promise<Channel> {
  return invoke<Channel>("create_channel", { name, topic });
}

export function renameChannel(
  channelId: string,
  name: string,
  topic: string,
): Promise<Channel> {
  return invoke<Channel>("rename_channel", { channelId, name, topic });
}

export function deleteChannel(channelId: string): Promise<Channel> {
  return invoke<Channel>("delete_channel", { channelId });
}

export function setChannelPinned(channelId: string, pinned: boolean): Promise<Channel> {
  return invoke<Channel>("set_channel_pinned", { channelId, pinned });
}

export function clearChannelMessages(channelId: string): Promise<number> {
  return invoke<number>("clear_channel_messages", { channelId });
}

export function listMessages(channelId: string, limit = 200): Promise<ChannelMessage[]> {
  return invoke<ChannelMessage[]>("list_messages", { channelId, limit });
}


/** Create a group conversation with an ordered participant list. */
export function createGroupConversation(
  title: string | null,
  agentIds: string[],
  routerEnabled: boolean,
  defaultResponder: string | null,
  worktreeProjectId: string | null = null,
): Promise<Channel> {
  return invoke<Channel>("create_conversation", {
    title,
    agentIds,
    routerEnabled,
    defaultResponder,
    worktreeProjectId,
  });
}

export function listConversationSummaries(): Promise<ConversationSummary[]> {
  return invoke<ConversationSummary[]>("list_conversation_summaries");
}


export function listConversationTurns(
  channelId: string,
  limit = 50,
): Promise<ConversationTurn[]> {
  return invoke<ConversationTurn[]>("list_conversation_turns", { channelId, limit });
}

export function getConversationContext(channelId: string): Promise<ConversationContext> {
  return invoke<ConversationContext>("get_conversation_context", { channelId });
}

/** Rebuild what one participant's next turn would send. */
export function getConversationContextPreview(
  channelId: string,
  agentId: string,
  draft?: string,
  planMode = false,
): Promise<ContextPreview> {
  return invoke<ContextPreview>("get_conversation_context_preview", {
    channelId,
    agentId,
    draft: draft ?? null,
    planMode,
  });
}

/** Rebuild the first request one task run sent. */
export function getTaskRunContextPreview(runId: string): Promise<ContextPreview> {
  return invoke<ContextPreview>("get_task_run_context_preview", { runId });
}

/** The redacted prompt snapshots recorded for a run, oldest first. */
export function listRunPromptSnapshots(
  runId: string,
): Promise<PromptSnapshotSummary[]> {
  return invoke<PromptSnapshotSummary[]>("list_run_prompt_snapshots", { runId });
}

/** The newest prompt snapshots in the workspace, for the audit view. */
export function listRecentPromptSnapshots(
  limit = 100,
): Promise<PromptSnapshotSummary[]> {
  return invoke<PromptSnapshotSummary[]>("list_recent_prompt_snapshots", { limit });
}

/** One recorded prompt snapshot with the call links it belongs to. */
export function getLlmPromptSnapshot(
  callId: string,
): Promise<PromptSnapshotDetail | null> {
  return invoke<PromptSnapshotDetail | null>("get_llm_prompt_snapshot", { callId });
}

export function getPromptSnapshotSettings(): Promise<PromptSnapshotSettings> {
  return invoke<PromptSnapshotSettings>("get_prompt_snapshot_settings");
}

export function updatePromptSnapshotSettings(
  enabled: boolean | null,
  retentionDays: number | null,
): Promise<PromptSnapshotSettings> {
  return invoke<PromptSnapshotSettings>("update_prompt_snapshot_settings", {
    enabled,
    retentionDays,
  });
}

/** Delete expired snapshots now and report how many went. */
export function purgePromptSnapshots(): Promise<number> {
  return invoke<number>("purge_prompt_snapshots");
}

export function updateConversationSettings(
  channelId: string,
  autoCompact: boolean,
  compactThreshold: number,
  routerEnabled?: boolean,
  defaultResponder?: string | null,
  routingMode?: RoutingMode,
  mutedParticipants?: string[],
  replyCleanup?: boolean,
  providerId?: string | null,
  model?: string,
  modelFollowsDefault?: boolean,
  worktreeEnabled?: boolean,
  worktreeProjectId?: string | null,
): Promise<ConversationContext> {
  return invoke<ConversationContext>("update_conversation_settings", {
    channelId,
    autoCompact,
    compactThreshold,
    routerEnabled,
    defaultResponder,
    routingMode,
    mutedParticipants,
    replyCleanup,
    providerId,
    model,
    modelFollowsDefault,
    worktreeEnabled,
    worktreeProjectId,
  });
}

export function compactConversation(
  channelId: string,
  agentId?: string,
): Promise<CompactionOutcome> {
  return invoke<CompactionOutcome>("compact_conversation", { channelId, agentId });
}

export function clearConversationContext(
  channelId: string,
  agentId?: string,
): Promise<number> {
  return invoke<number>("clear_conversation_context", { channelId, agentId });
}

export function getMemoryNotes(channelId?: string): Promise<MemoryNotes> {
  return invoke<MemoryNotes>("get_memory_notes", { channelId });
}

export function saveMemoryNote(content: string, channelId?: string): Promise<NoteSave> {
  return invoke<NoteSave>("save_memory_note", { channelId, content });
}

export function deleteMemoryNote(channelId: string): Promise<number> {
  return invoke<number>("delete_memory_note", { channelId });
}

export function getMemorySettings(): Promise<MemorySettings> {
  return invoke<MemorySettings>("get_memory_settings");
}

export function updateMemorySettings(
  update: MemorySettingsUpdate,
): Promise<MemorySettings> {
  return invoke<MemorySettings>("update_memory_settings", {
    extractionEnabled: update.extractionEnabled,
    recallEnabled: update.recallEnabled,
    notesBudgetTokens: update.notesBudgetTokens,
    recallBudgetTokens: update.recallBudgetTokens,
  });
}

export function listMemoryEntries(filter: MemoryFilter = {}): Promise<MemoryEntry[]> {
  return invoke<MemoryEntry[]>("list_memory_entries", {
    status: filter.status,
    agentId: filter.agentId,
    channelId: filter.channelId,
  });
}

export function addMemoryEntry(
  content: string,
  kind: MemoryKind,
  options: { agentId?: string; channelId?: string; pinned?: boolean } = {},
): Promise<MemorySave> {
  return invoke<MemorySave>("add_memory_entry", { content, kind, ...options });
}

export function updateMemoryEntry(
  entryId: string,
  update: MemoryEntryUpdate,
): Promise<MemorySave> {
  return invoke<MemorySave>("update_memory_entry", { entryId, ...update });
}

export function approveMemoryEntry(entryId: string): Promise<MemoryEntry> {
  return invoke<MemoryEntry>("approve_memory_entry", { entryId });
}

export function dismissMemoryEntry(entryId: string): Promise<MemoryEntry> {
  return invoke<MemoryEntry>("dismiss_memory_entry", { entryId });
}

export function archiveMemoryEntry(entryId: string): Promise<MemoryEntry> {
  return invoke<MemoryEntry>("archive_memory_entry", { entryId });
}

export function deleteMemoryEntry(entryId: string): Promise<number> {
  return invoke<number>("delete_memory_entry", { entryId });
}


export function postMessage(
  channelId: string,
  content: string,
  approvalLevel: ApprovalLevel,
): Promise<ChannelMessage> {
  return invoke<ChannelMessage>("post_message", { channelId, content, approvalLevel });
}

export function onCowbotEvent(handler: (event: CowEvent) => void): Promise<UnlistenFn> {
  return listen<CowEvent>("cowbot-event", (event) => handler(event.payload));
}

export function previewMemoryRecall(
  agentId: string,
  query: string,
  channelId: string | null,
): Promise<RecalledMemory | null> {
  return invoke<RecalledMemory | null>("preview_memory_recall", {
    agentId,
    query,
    channelId,
  });
}

export function listAgents(): Promise<AgentProfile[]> {
  return invoke<AgentProfile[]>("list_agents");
}

export function automationPresetFields(
  expression: string,
): Promise<PresetFields | null> {
  return invoke<PresetFields | null>("automation_preset_fields", { expression });
}

export function listAutomations(): Promise<Automation[]> {
  return invoke<Automation[]>("list_automations");
}

export function getAutomation(id: AutomationId): Promise<Automation | null> {
  return invoke<Automation | null>("get_automation", { automationId: id });
}

export function createAutomation(automation: NewAutomation): Promise<Automation> {
  return invoke<Automation>("create_automation", { automation });
}

export function updateAutomation(
  id: AutomationId,
  update: AutomationUpdate,
): Promise<Automation> {
  return invoke<Automation>("update_automation", { automationId: id, update });
}

export function deleteAutomation(id: AutomationId): Promise<void> {
  return invoke<void>("delete_automation", { automationId: id });
}

export function listAutomationRuns(
  id: AutomationId,
  limit?: number,
): Promise<AutomationRun[]> {
  return invoke<AutomationRun[]>("list_automation_runs", { automationId: id, limit });
}

export function runAutomationNow(id: AutomationId): Promise<AutomationRun> {
  return invoke<AutomationRun>("run_automation_now", { automationId: id });
}

export function listIntegrations(): Promise<IntegrationView[]> {
  return invoke<IntegrationView[]>("list_integrations");
}

export function createIntegration(
  kind: string,
  label: string,
  config: unknown,
): Promise<IntegrationView> {
  return invoke<IntegrationView>("create_integration", { kind, label, config });
}

export function revokeIntegration(integrationId: string): Promise<void> {
  return invoke<void>("revoke_integration", { integrationId });
}

export function listIntegrationBindings(integrationId: string): Promise<BindingView[]> {
  return invoke<BindingView[]>("list_integration_bindings", { integrationId });
}

export function bindIntegrationChannel(
  integrationId: string,
  externalId: string,
  channelId: string,
  agentId: string | null,
): Promise<BindingView> {
  return invoke<BindingView>("bind_integration_channel", {
    integrationId,
    externalId,
    channelId,
    agentId,
  });
}

export function unbindIntegrationChannel(
  integrationId: string,
  externalId: string,
): Promise<void> {
  return invoke<void>("unbind_integration_channel", { integrationId, externalId });
}

export function listIntegrationAskers(
  integrationId: string,
  externalId: string,
): Promise<AskerView[]> {
  return invoke<AskerView[]>("list_integration_askers", { integrationId, externalId });
}

export function addIntegrationAsker(
  integrationId: string,
  externalId: string,
  userId: string,
): Promise<AskerView[]> {
  return invoke<AskerView[]>("add_integration_asker", {
    integrationId,
    externalId,
    userId,
  });
}

export function removeIntegrationAsker(
  integrationId: string,
  externalId: string,
  userId: string,
): Promise<AskerView[]> {
  return invoke<AskerView[]>("remove_integration_asker", {
    integrationId,
    externalId,
    userId,
  });
}

export function listTemplates(): Promise<TemplateDocument[]> {
  return invoke<TemplateDocument[]>("list_templates");
}

export function instantiateAgents(templateId: string): Promise<AgentProfile[]> {
  return invoke<AgentProfile[]>("instantiate_agents", { templateId });
}

export function updateAgent(
  agentId: string,
  name: string,
  role: string,
  tools: string[],
  /** Omitted keeps the agent's picture; an empty string removes it. */
  avatar?: string,
): Promise<AgentProfile> {
  return invoke<AgentProfile>("update_agent", {
    agentId,
    name,
    role,
    tools,
    avatar,
  });
}

export function listAvailableTools(): Promise<ToolDefinition[]> {
  return invoke<ToolDefinition[]>("list_available_tools");
}

export function createTask(input: {
  description: string;
  expectedOutput: string;
  assignee: string;
  channelId: string | null;
  approvalLevel: ApprovalLevel;
  worktree: { projectId: string; baseBranch: string } | null;
}): Promise<Task> {
  return invoke<Task>("create_task", {
    description: input.description,
    expectedOutput: input.expectedOutput,
    assignee: input.assignee,
    channelId: input.channelId,
    approvalLevel: input.approvalLevel,
    worktree: input.worktree,
  });
}

export function listTasks(): Promise<Task[]> {
  return invoke<Task[]>("list_tasks");
}

export function listRunTasks(taskId: string): Promise<Task[]> {
  return invoke<Task[]>("list_run_tasks", { taskId });
}

export function getTaskWorktree(taskId: string): Promise<TaskWorktree | null> {
  return invoke<TaskWorktree | null>("get_task_worktree", { taskId });
}

export function taskWorktreeDiff(taskId: string): Promise<TaskWorktreeDiff> {
  return invoke<TaskWorktreeDiff>("task_worktree_diff", { taskId });
}

export function discardTaskWorktree(taskId: string): Promise<TaskWorktree> {
  return invoke<TaskWorktree>("discard_task_worktree", { taskId });
}

/** Store a free-text checkpoint on a worktree record (ADR-0092). */
export function setTaskWorktreeStatusComment(
  taskId: string,
  comment: string,
): Promise<TaskWorktree> {
  return invoke<TaskWorktree>("set_task_worktree_status_comment", {
    taskId,
    comment,
  });
}

export function listTaskOverview(): Promise<TaskOverviewEntry[]> {
  return invoke<TaskOverviewEntry[]>("list_task_overview");
}

/** Derived status, unread state, and mute of one sidebar session (ADR-0093). */
export function getSessionStatus(channelId: string): Promise<SessionStatusView> {
  return invoke<SessionStatusView>("get_session_status", { channelId });
}

/** Derived status for every sidebar session at once. */
export function listSessionStatuses(): Promise<SessionStatusView[]> {
  return invoke<SessionStatusView[]>("list_session_statuses");
}

/** Mark a session read now (when the user opens it). */
export function markSessionRead(channelId: string): Promise<SessionFlags> {
  return invoke<SessionFlags>("mark_session_read", { channelId });
}

/** Mark a session unread again so the bell shows without a new reply. */
export function markSessionUnread(channelId: string): Promise<SessionFlags> {
  return invoke<SessionFlags>("mark_session_unread", { channelId });
}

/** Mute or unmute one session's unread bell and notifications (ADR-0093). */
export function setSessionMuted(
  channelId: string,
  muted: boolean,
): Promise<SessionFlags> {
  return invoke<SessionFlags>("set_session_muted", { channelId, muted });
}

/** Whether this device mutes every session in the current workspace (ADR-0093). */
export function getWorkspaceMuted(): Promise<boolean> {
  return invoke<boolean>("get_workspace_muted");
}

/** Mute or unmute every session in the current workspace (ADR-0093). */
export function setWorkspaceMuted(muted: boolean): Promise<boolean> {
  return invoke<boolean>("set_workspace_muted", { muted });
}

/** Live partial status updates for sidebar rows and the inspector. */
export function onSessionStatus(
  handler: (event: SessionStatusEvent) => void,
): Promise<UnlistenFn> {
  return listen<SessionStatusEvent>("cowbot-session-status", (event) =>
    handler(event.payload),
  );
}

export function runTask(taskId: string, approvalLevel: ApprovalLevel): Promise<void> {
  return invoke<void>("run_task", { taskId, approvalLevel });
}

export interface RunFinished {
  task_id: string;
  ok: boolean;
  error: string | null;
}

export function onRunFinished(handler: (event: RunFinished) => void): Promise<UnlistenFn> {
  return listen<RunFinished>("cowbot-run-finished", (event) => handler(event.payload));
}

export interface ChannelReplyFinished {
  message_id: string;
  reply_count: number;
  error: string | null;
  replied: string[];
  failed: string[];
  skipped: string[];
  selected: string[];
  route: string | null;
  turn_id: string | null;
}

export function onChannelReply(handler: (event: ChannelReplyFinished) => void): Promise<UnlistenFn> {
  return listen<ChannelReplyFinished>("cowbot-channel-reply", (event) =>
    handler(event.payload),
  );
}

export function cancelTask(taskId: string, reason: string): Promise<void> {
  return invoke<void>("cancel_task", { taskId, reason });
}

/// Stop a running turn; returns whether a live turn was stopped (ADR-0041).
export function cancelTurn(turnId: string): Promise<boolean> {
  return invoke<boolean>("cancel_turn", { turnId });
}

export function archiveTask(taskId: string): Promise<Task> {
  return invoke<Task>("archive_task", { taskId });
}

export function unarchiveTask(taskId: string): Promise<Task> {
  return invoke<Task>("unarchive_task", { taskId });
}

export function approveTaskPlan(taskId: string): Promise<Task> {
  return invoke<Task>("approve_task_plan", { taskId });
}

/** Answer a parked agent's question; the assignment resumes with it. */
export function answerQuestion(
  assignmentId: string,
  answer: string,
): Promise<Assignment> {
  return invoke<Assignment>("answer_question", { assignmentId, answer });
}

export function listAssignments(taskId: string): Promise<Assignment[]> {
  return invoke<Assignment[]>("list_assignments", { taskId });
}

export function listAssignmentEvents(assignmentId: string): Promise<AssignmentEvent[]> {
  return invoke<AssignmentEvent[]>("list_assignment_events", { assignmentId });
}

export function listRuns(taskId: string): Promise<Run[]> {
  return invoke<Run[]>("list_runs", { taskId });
}

export function listToolCalls(runId: string): Promise<ToolCallRecord[]> {
  return invoke<ToolCallRecord[]>("list_tool_calls", { runId });
}

export function pendingApprovals(): Promise<Approval[]> {
  return invoke<Approval[]>("pending_approvals");
}

export function decideApproval(
  approvalId: string,
  approved: boolean,
  forSession = false,
): Promise<Approval> {
  return invoke<Approval>("decide_approval", { approvalId, approved, forSession });
}

export function getSessionDecisions(): Promise<SessionDecisionEntry[]> {
  return invoke<SessionDecisionEntry[]>("session_decisions");
}

export function clearSessionDecisions(): Promise<void> {
  return invoke<void>("clear_session_decisions");
}

export function listPermissionRules(): Promise<PermissionRule[]> {
  return invoke<PermissionRule[]>("list_permission_rules");
}

export function createPermissionRule(
  tool: string,
  command: string | null,
  decision: RuleDecision,
): Promise<PermissionRule> {
  return invoke<PermissionRule>("create_permission_rule", {
    tool,
    command,
    decision,
  });
}

export function setPermissionRuleEnabled(
  ruleId: string,
  enabled: boolean,
): Promise<PermissionRule> {
  return invoke<PermissionRule>("set_permission_rule_enabled", {
    ruleId,
    enabled,
  });
}

export function deletePermissionRule(ruleId: string): Promise<void> {
  return invoke<void>("delete_permission_rule", { ruleId });
}

export function getWorkspacePolicy(): Promise<WorkspacePolicy> {
  return invoke<WorkspacePolicy>("get_workspace_policy");
}

export function setBypassCritical(
  bypassCritical: WorkspacePolicy["bypass_critical"],
): Promise<WorkspacePolicy> {
  return invoke<WorkspacePolicy>("set_bypass_critical", { bypassCritical });
}

export function getAuditEvents(
  limit = 200,
  source: string | null = null,
): Promise<AuditEvent[]> {
  return invoke<AuditEvent[]>("list_audit_events", { limit, source });
}

export function getUsageReport(
  range: UsageRange,
  groupBy: UsageGroupBy,
): Promise<UsageView> {
  return invoke<UsageView>("get_usage_report", { range, groupBy });
}

export function getModelSettings(): Promise<ModelSettings> {
  return invoke<ModelSettings>("get_model_settings");
}

/** Whether this device is signed in to CowBot's official API (ADR-0079). */
export function officialStatus(): Promise<OfficialStatus> {
  return invoke<OfficialStatus>("official_status");
}

/// Sign in with the account shared by cowbot.top.
///
/// The password is used in the backend and dropped; what comes back is the
/// provider the account owns. Never a key.
export function officialSignIn(
  username: string,
  password: string,
): Promise<ModelSettings> {
  return invoke<ModelSettings>("official_sign_in", { username, password });
}

/** Sign out of the account, keeping the key it created. */
export function officialSignOut(): Promise<ModelSettings> {
  return invoke<ModelSettings>("official_sign_out");
}

/** Arrange CowBot's relay around a key made on cowbot.top. */
export function officialUseKey(apiKey: string): Promise<ModelSettings> {
  return invoke<ModelSettings>("official_use_key", { apiKey });
}

/** The official account's balance and recent movements (ADR-0079). */
export function officialCredit(): Promise<OfficialCredit> {
  return invoke<OfficialCredit>("official_credit");
}

/** Credit a redeem code and read the wallet back. */
export function officialRedeem(code: string): Promise<OfficialCredit> {
  return invoke<OfficialCredit>("official_redeem", { code });
}

export function saveModelProvider(input: {
  providerId: string | null;
  protocol: ProviderProtocol;
  name: string;
  baseUrl: string;
  models: string[];
  model: string;
  modelMetadata: Record<string, ModelMetadata>;
  apiKey: string;
  clearApiKey: boolean;
}): Promise<ModelSettings> {
  return invoke<ModelSettings>("save_model_provider", {
    draft: {
      providerId: input.providerId,
      protocol: input.protocol,
      name: input.name,
      baseUrl: input.baseUrl,
      models: input.models,
      model: input.model,
      modelMetadata: input.modelMetadata,
      apiKey: input.apiKey,
      clearApiKey: input.clearApiKey,
    },
  });
}

export function deleteModelProvider(providerId: string): Promise<ModelSettings> {
  return invoke<ModelSettings>("delete_model_provider", { providerId });
}

export function activateModelProvider(providerId: string | null): Promise<ModelSettings> {
  return invoke<ModelSettings>("activate_model_provider", { providerId });
}

export function setActiveModel(
  providerId: string,
  model: string,
): Promise<ModelSettings> {
  return invoke<ModelSettings>("set_active_model", { providerId, model });
}

export function testModelProvider(input: {
  providerId: string | null;
  protocol: ProviderProtocol;
  baseUrl: string;
  model: string;
  apiKey: string;
}): Promise<string> {
  return invoke<string>("test_model_provider", {
    providerId: input.providerId,
    protocol: input.protocol,
    baseUrl: input.baseUrl,
    model: input.model,
    apiKey: input.apiKey,
  });
}

/// One model an endpoint reports. `contextWindow` is null when the endpoint
/// does not advertise one, and is never guessed.
export interface FetchedModel {
  id: string;
  contextWindow: number | null;
  maxOutputTokens: number | null;
}

export function fetchProviderModels(input: {
  providerId: string | null;
  protocol: ProviderProtocol;
  baseUrl: string;
  apiKey: string;
}): Promise<FetchedModel[]> {
  return invoke<FetchedModel[]>("fetch_provider_models", {
    providerId: input.providerId,
    protocol: input.protocol,
    baseUrl: input.baseUrl,
    apiKey: input.apiKey,
  });
}

export function getOnboardingState(): Promise<OnboardingState> {
  return invoke<OnboardingState>("get_onboarding_state");
}

export function getStartupStatus(): Promise<StartupStatus> {
  return invoke<StartupStatus>("get_startup_status");
}

export function resolveStartup(action: StartupAction): Promise<StartupStatus> {
  return invoke<StartupStatus>("resolve_startup", { action });
}

export function quitApp(): Promise<void> {
  return invoke<void>("quit_app");
}

/** Label the tray menu in the interface language; the shell cannot read it. */
export function setTrayLabels(open: string, quit: string): Promise<void> {
  return invoke<void>("set_tray_labels", { open, quit });
}

/** Whether closing the window hides CowBot to the tray instead of quitting. */
export function getCloseToTray(): Promise<boolean> {
  return invoke<boolean>("get_close_to_tray");
}

export function setCloseToTray(enabled: boolean): Promise<void> {
  return invoke<void>("set_close_to_tray", { enabled });
}

/** Whether a settled run or a waiting approval raises a system notification. */
export function getNotificationsEnabled(): Promise<boolean> {
  return invoke<boolean>("get_notifications_enabled");
}

export function setNotificationsEnabled(enabled: boolean): Promise<void> {
  return invoke<void>("set_notifications_enabled", { enabled });
}

/** The device-local notification sound choice (ADR-0093). */
export type NotificationSound = "default" | "silent" | "ping" | "pop" | "chime";

export function getNotificationsSound(): Promise<NotificationSound> {
  return invoke<NotificationSound>("get_notifications_sound");
}

export function setNotificationsSound(sound: NotificationSound): Promise<void> {
  return invoke<void>("set_notifications_sound", { sound });
}

/**
 * The tray's Quit was refused because a task or channel turn is still running.
 *
 * The shell reveals the window first, so the notice lands somewhere visible.
 */
export function onTrayQuitBlocked(handler: () => void): Promise<UnlistenFn> {
  return listen("cowbot-tray-quit-blocked", () => handler());
}

/**
 * Whether opening another profile opens it in its own window (ADR-0089).
 *
 * Device-wide and off by default: off keeps the restart-based switch every
 * existing installation has.
 */
export function getOpenProfilesInWindows(): Promise<boolean> {
  return invoke<boolean>("get_open_profiles_in_windows");
}

export function setOpenProfilesInWindows(enabled: boolean): Promise<void> {
  return invoke<void>("set_open_profiles_in_windows", { enabled });
}

/** The profile databases windows currently have open. */
export function listOpenProfileWindows(): Promise<string[]> {
  return invoke<string[]>("list_open_profile_windows");
}

/**
 * Open a profile in its own window, or focus the window already showing it.
 *
 * Resolves `true` when a window was created and `false` when an existing one
 * was focused.
 */
export function openProfileWindow(database: string): Promise<boolean> {
  return invoke<boolean>("open_profile_window", { database });
}

/** Close the window showing a profile; refused while its work is running. */
export function closeProfileWindow(label: string): Promise<void> {
  return invoke<void>("close_profile_window", { label });
}

export function setDatabaseDirectory(path: string): Promise<void> {
  return invoke<void>("set_database_directory", { path });
}

export function completeOnboarding(): Promise<OnboardingState> {
  return invoke<OnboardingState>("complete_onboarding");
}

export function listWorkspaces(): Promise<WorkspaceSummary[]> {
  return invoke<WorkspaceSummary[]>("list_workspaces");
}

export function getServerSettings(): Promise<ServerSettings> {
  return invoke<ServerSettings>("get_server_settings");
}

/** Sign in against a server without changing where this device points. */
export function probeServer(
  baseUrl: string,
  email: string,
  password: string,
): Promise<ServerProbe> {
  return invoke<ServerProbe>("probe_server", { baseUrl, email, password });
}

/** Save a server connection as this device's backend and restart into it. */
export function connectServer(
  baseUrl: string,
  email: string,
  password: string,
  workspaceId: string,
): Promise<void> {
  return invoke<void>("connect_server", {
    baseUrl,
    email,
    password,
    workspaceId,
  });
}

export function listServerWorkspaces(): Promise<ServerWorkspace[]> {
  return invoke<ServerWorkspace[]>("list_server_workspaces");
}

/**
 * Every workspace this device can open, whichever backend it is in.
 *
 * One list for the sidebar switcher: local mode answers with the registered
 * databases, server mode with the account's workspaces. A device is in one mode
 * at a time, so the two never mix.
 */
export function listWorkspaceChoices(): Promise<WorkspaceChoice[]> {
  return invoke<WorkspaceChoice[]>("list_workspace_choices");
}

export function switchServerWorkspace(workspaceId: string): Promise<void> {
  return invoke<void>("switch_server_workspace", { workspaceId });
}

/** Return to the local workspace, keeping the saved server session. */
export function useLocalBackend(): Promise<void> {
  return invoke<void>("use_local_backend");
}

/** Forget the saved server session and return to the local workspace. */
export function disconnectServer(): Promise<void> {
  return invoke<void>("disconnect_server");
}

/**
 * Join a server by redeeming an invitation, creating the account if needed.
 *
 * The counterpart of {@link connectServer} for someone who has never signed in:
 * the invitation is the credential. Saves the connection and restarts.
 */
export function redeemInvite(
  baseUrl: string,
  inviteToken: string,
  name: string,
  email: string,
  password: string,
): Promise<void> {
  return invoke<void>("redeem_invite", {
    baseUrl,
    inviteToken,
    name,
    email,
    password,
  });
}

/** Everyone in the open workspace, with their role. */
export function getMembers(): Promise<MemberView[]> {
  return invoke<MemberView[]>("get_members");
}

/**
 * Create an account on a server that allows it, save the connection, and
 * restart into it (ADR-0077).
 */
export function registerServer(
  baseUrl: string,
  name: string,
  email: string,
  password: string,
): Promise<void> {
  return invoke<void>("register_server", { baseUrl, name, email, password });
}

/** The signed-in account's wallet and newest ledger rows. */
export function getCredit(
  limit?: number,
  offset?: number,
): Promise<CreditStatement> {
  return invoke<CreditStatement>("get_credit", { limit, offset });
}

/** Apply a prepaid code to the signed-in account's wallet. */
export function redeemCredit(code: string): Promise<CreditView> {
  return invoke<CreditView>("redeem_credit", { code });
}

/** Change a member's role. The server decides whether this caller may. */
export function setMemberRole(userId: string, role: Role): Promise<MemberView> {
  return invoke<MemberView>("set_member_role", { userId, role });
}

/** Remove a member. Their account and their past messages stay. */
export function removeMember(userId: string): Promise<void> {
  return invoke<void>("remove_member", { userId });
}

/** Invitations that are still redeemable, without their tokens. */
export function listInvites(): Promise<InviteView[]> {
  return invoke<InviteView[]>("list_invites");
}

/** Mint an invitation and return its token. This is the only copy of it. */
export function createInvite(role: Role): Promise<InviteGrant> {
  return invoke<InviteGrant>("create_invite", { role });
}

/** Cancel an invitation nobody has redeemed yet. */
export function revokeInvite(inviteId: string): Promise<void> {
  return invoke<void>("revoke_invite", { inviteId });
}

/**
 * Join a workspace this account was invited to, without leaving the one open.
 *
 * The new workspace appears in the picker afterwards; switching to it is the
 * existing restart-into-it path.
 */
export function acceptInvite(token: string): Promise<ServerWorkspace> {
  return invoke<ServerWorkspace>("accept_invite", { token });
}

export function switchWorkspace(database: string): Promise<void> {
  return invoke<void>("switch_workspace", { database });
}

export function exportWorkspace(path: string): Promise<string> {
  return invoke<string>("export_workspace", { path });
}

export function importWorkspace(path: string): Promise<void> {
  return invoke<void>("import_workspace", { path });
}

/** Read another bot application's folder and return its grouped review plan. */
export function previewExternalBot(folder: string): Promise<ExternalBotPlan> {
  return invoke<ExternalBotPlan>("preview_external_bot", { folder });
}

/** Confirm a reviewed external bot import; creates automations paused. */
export function applyExternalBot(
  folder: string,
): Promise<ExternalBotImportResult> {
  return invoke<ExternalBotImportResult>("apply_external_bot", { folder });
}

export function createWorkspace(name: string): Promise<void> {
  return invoke<void>("create_workspace", { name });
}

export function listProjects(): Promise<Project[]> {
  return invoke<Project[]>("list_projects");
}

export function listCommands(): Promise<CommandInfo[]> {
  return invoke<CommandInfo[]>("list_commands");
}

export function parseCommand(input: string): Promise<CommandParseResult> {
  return invoke<CommandParseResult>("parse_command", { input });
}

export function askSideQuestion(
  channelId: string,
  question: string,
  options: {
    agentId?: string;
    model?: string;
    approvalLevel?: ApprovalLevel;
  } = {},
): Promise<SideAnswer> {
  return invoke<SideAnswer>("ask_side_question", {
    channelId,
    question,
    agentId: options.agentId,
    model: options.model,
    approvalLevel: options.approvalLevel,
  });
}

export function addProject(path: string): Promise<Project[]> {
  return invoke<Project[]>("add_project", { path });
}

export function removeProject(projectId: string): Promise<Project[]> {
  return invoke<Project[]>("remove_project", { projectId });
}

export function listProjectBranches(projectId: string): Promise<ProjectBranches> {
  return invoke<ProjectBranches>("list_project_branches", { projectId });
}

/** Save a project's worktree shared directories and setup/archive scripts. */
export function updateProjectWorktreeConfig(
  projectId: string,
  worktreeSharedDirs: string[],
  worktreeSetup: string | null,
  worktreeArchive: string | null,
): Promise<Project[]> {
  return invoke<Project[]>("update_project_worktree_config", {
    projectId,
    config: {
      worktree_shared_dirs: worktreeSharedDirs,
      worktree_setup: worktreeSetup,
      worktree_archive: worktreeArchive,
    },
  });
}

export function getAppInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("get_app_info");
}

/** Stored interface locale preference (`system`, `en`, or a locale tag). */
export function getUiLocale(): Promise<string | null> {
  return invoke<string | null>("get_ui_locale");
}

/** Whether agent names show a `bot` tag in the interface. */
export function getShowAgentBotTags(): Promise<boolean> {
  return invoke<boolean>("get_show_agent_bot_tags");
}

export function setShowAgentBotTags(enabled: boolean): Promise<void> {
  return invoke<void>("set_show_agent_bot_tags", { enabled });
}

export function setUiLocale(locale: string): Promise<void> {
  return invoke<void>("set_ui_locale", { locale });
}

/** The saved interface skin and mode, plus the skins this build knows. */
export function getAppearance(): Promise<AppearanceView> {
  return invoke<AppearanceView>("get_appearance");
}

/** Persist the light / dark / system mode. */
export function setAppearanceMode(mode: SkinMode): Promise<void> {
  return invoke<void>("set_appearance_mode", { mode });
}

/** Persist the active skin id. */
export function setActiveSkin(id: string): Promise<void> {
  return invoke<void>("set_active_skin", { id });
}

/** Add or replace a custom skin. */
export function upsertCustomSkin(skin: CustomSkin): Promise<void> {
  return invoke<void>("upsert_custom_skin", { skin });
}

/** Remove a custom skin. */
export function deleteCustomSkin(id: string): Promise<void> {
  return invoke<void>("delete_custom_skin", { id });
}

/** Validate a `.cowskin` document without storing it. */
export function parseSkinText(text: string): Promise<CustomSkin> {
  return invoke<CustomSkin>("parse_skin_text", { text });
}

/** Read a `.cowskin` file and store the skin in it. */
export function importSkinFile(path: string): Promise<CustomSkin> {
  return invoke<CustomSkin>("import_skin_file", { path });
}

/** Write a stored skin to `path`. */
export function exportSkinFile(id: string, path: string): Promise<void> {
  return invoke<void>("export_skin_file", { id, path });
}

export function setAutoCheckUpdates(enabled: boolean): Promise<void> {
  return invoke<void>("set_auto_check_updates", { enabled });
}

export function restartApp(): Promise<void> {
  return invoke<void>("restart_app");
}
