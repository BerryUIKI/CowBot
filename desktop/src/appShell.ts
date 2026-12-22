//! The shell state handed to the extracted App views (ADR-0095): the
//! component props, each derived from the App component's own types so the
//! shared interface cannot drift from the state it describes.

import type {
  Dispatch,
  FormEvent,
  KeyboardEvent as ReactKeyboardEvent,
  MouseEvent as ReactMouseEvent,
  ReactElement,
  RefObject,
  SetStateAction,
} from "react";

import type {
  AgentProfile,
  Approval,
  ApprovalLevel,
  ApprovalRisk,
  Channel,
  ChannelMessage,
  ClientSession,
  ConversationContext,
  ConversationParticipantView,
  ConversationSummary,
  OnboardingState,
  Project,
  ProjectBranches,
  RoutingMode,
  SessionStatusView,
  SideAnswer,
  Task,
  TaskOverviewEntry,
  TemplateDocument,
  ToolCallDetail,
  ToolDefinition,
} from "./types";
import type { TranslationKey, TranslationVars } from "./i18n/catalog";
import type { ArgumentSuggestion } from "./commandActions";
import type { SettingsSection } from "./SettingsView";
import type { InspectorTab } from "./Inspector";
import type { Updater } from "./updater";
import type { CommandInfo } from "./types";
import type { DialogState, MenuState, PendingReply, View } from "./appHelpers";
import type { ContextMenuItem } from "./ContextMenu";

export interface AppShell {
  acceptArgument: (suggestion: ArgumentSuggestion) => void;
  acceptCommand: (command: CommandInfo) => void;
  acceptMention: (name: string) => void;
  activeArgumentIndex: number;
  activeCommandIndex: number;
  activeMentionIndex: number;
  activeOverviewByChannel: Map<string, TaskOverviewEntry[]>;
  agents: AgentProfile[];
  approvalDetails: Record<string, ApprovalRisk>;
  approvals: Approval[];
  argumentCandidates: ArgumentSuggestion[];
  availableProjects: Project[];
  availableTools: ToolDefinition[];
  boardRows: { channel: Channel; name: string; view: SessionStatusView; }[];
  busy: string | null;
  channelApproval: ApprovalLevel;
  channelIsStreaming: boolean;
  channelMentionNames: AgentProfile[];
  channelName: string;
  channelNameRef: RefObject<HTMLInputElement | null>;
  channelStreams: { name: string; channelId: string | null; runId: string | null; agentId: string | null; text: string; reasoning: string; tools: { name: string; running: boolean; }[]; id: string; }[];
  channelTopic: string;
  channels: Channel[];
  chatRows: ({ kind: "agent"; agent: AgentProfile; channel: Channel; } | { kind: "channel"; channel: Channel; })[];
  clearContextForChannel: (channel: Channel, agentId?: string | undefined) => Promise<void>;
  closeDialog: () => void;
  commandAsMessage: boolean;
  commandCandidates: CommandInfo[];
  commandCatalogue: CommandInfo[];
  commandHint: string | null;
  compactChannel: (channel: Channel, agentId?: string | undefined) => Promise<void>;
  composerModelLabel: string;
  composerModelTitle: string;
  composerRef: RefObject<HTMLTextAreaElement | null>;
  composerTarget: string;
  contextBusy: boolean;
  contextInspectorPanel: ReactElement;
  contextOpenSignal: number;
  conversationContext: ConversationContext | null;
  conversationDefaultResponder: string;
  conversationFull: boolean;
  conversationIds: string[];
  conversationParticipantAvatars: string[];
  conversationParticipantNames: string[];
  conversationParticipants: ConversationParticipantView[];
  conversationRouter: boolean;
  conversationRows: { channel: Channel; }[];
  conversationScope: ConversationContext | null;
  conversationSummaries: Record<string, ConversationSummary>;
  conversationTitle: string;
  conversationWorktreeProject: string;
  creatingChannel: boolean;
  creatingConversation: boolean;
  creatingTask: boolean;
  defaultResponderName: string | null;
  dialog: DialogState;
  dialogAvatar: string;
  dialogBusy: boolean;
  dialogError: string | null;
  dialogName: string;
  dialogRole: string;
  dialogTools: string[];
  dialogTopic: string;
  draft: string;
  endRef: RefObject<HTMLDivElement | null>;
  error: string | null;
  handleAddAgents: () => Promise<void>;
  handleAddProject: (path: string) => Promise<void>;
  handleCompleteOnboarding: () => Promise<void>;
  handleComposerKeyDown: (event: ReactKeyboardEvent<HTMLTextAreaElement>) => void;
  handleCreateChannel: (event: FormEvent<HTMLFormElement>) => Promise<void>;
  handleCreateConversation: (event: FormEvent<HTMLFormElement>) => Promise<void>;
  handleCreateTask: (event: FormEvent<HTMLFormElement>) => Promise<void>;
  handleDecideApproval: (approval: Approval, approved: boolean, forSession?: boolean) => Promise<void>;
  handleMarkSessionRead: (channelId: string) => Promise<void>;
  handleMarkSessionUnread: (channelId: string) => Promise<void>;
  handleQuit: () => Promise<void>;
  handleRemoveProject: (project: Project) => Promise<void>;
  handleSetWorkspaceMuted: (muted: boolean) => Promise<void>;
  handleUpdateProjectWorktreeConfig: (project: Project, sharedDirs: string[], setup: string | null, archive: string | null) => Promise<void>;
  inlineApprovalTool: string | null;
  inlineApprovals: Approval[];
  inspectConversationContext: (agentId: string) => void;
  inspectorTab: InspectorTab | null;
  instantiateTemplate: (templateId: string) => Promise<AgentProfile[]>;
  languageOpen: boolean;
  loadError: string | null;
  loading: boolean;
  localRuntime: boolean;
  mentionCandidates: { key: string; name: string; broadcast: boolean; }[];
  menu: MenuState | null;
  menuItems: ContextMenuItem[];
  messages: ChannelMessage[];
  modelMenu: { x: number; y: number; } | null;
  modelMenuItems: ContextMenuItem[];
  moveConversationParticipant: (agentId: string, delta: number) => void;
  namingAgent: AgentProfile | null;
  normalizedQuery: string;
  notice: string | null;
  offlineNoticeKey: string | null;
  onboarding: OnboardingState | null;
  onboardingOpen: boolean;
  openBoard: () => void;
  openChannel: (channelId: string) => void;
  openEditAgentDialog: (agent: AgentProfile) => void;
  openExternal: (url: string) => void;
  openMenu: (event: ReactMouseEvent<Element, MouseEvent>, kind: "channel" | "conversation" | "agent", channel: Channel, agent?: AgentProfile | null) => void;
  openMenuFromButton: (event: ReactMouseEvent<HTMLButtonElement, MouseEvent>, kind: "channel" | "conversation" | "agent", channel: Channel, agent?: AgentProfile | null) => void;
  openMenuFromKey: (event: ReactKeyboardEvent<HTMLButtonElement>, kind: "channel" | "conversation" | "agent", channel: Channel, agent?: AgentProfile | null) => void;
  openModelMenu: (event: ReactMouseEvent<HTMLButtonElement, MouseEvent>) => void;
  openNewChannel: () => void;
  openNewConversation: () => void;
  openTask: (taskId: string) => void;
  overview: TaskOverviewEntry[];
  overviewNow: number;
  pendingReply: PendingReply | null;
  previewSnippet: (message: ChannelMessage, channel: Channel) => string;
  previews: Record<string, ChannelMessage | null>;
  profileMenuOpen: boolean;
  profileOpen: boolean;
  projectBranches: ProjectBranches | null;
  projectBranchesBusy: boolean;
  projects: Project[];
  query: string;
  refreshAgents: () => Promise<void>;
  refreshChannels: (preferredId?: string | undefined) => Promise<void>;
  refreshSessionStatuses: () => Promise<void>;
  refreshTasks: (preferredId?: string | undefined) => Promise<void>;
  rememberMessage: ChannelMessage | null;
  renderRouteLine: (message: ChannelMessage) => ReactElement | null;
  renderedMessages: { message: ChannelMessage; separator: string | null; }[];
  runningTasks: Set<string>;
  selectedAgent: AgentProfile | null;
  selectedChannel: Channel | null;
  selectedChannelLabel: string | undefined;
  selectedId: string | null;
  sendCommandDraft: () => Promise<void>;
  sendMessage: (text?: string) => Promise<boolean>;
  sending: boolean;
  session: ClientSession | null;
  sessionStatusNow: number;
  sessionStatuses: Record<string, SessionStatusView>;
  setArgumentDismissed: Dispatch<SetStateAction<boolean>>;
  setArgumentIndex: Dispatch<SetStateAction<number>>;
  setChannelApproval: Dispatch<SetStateAction<ApprovalLevel>>;
  setChannelName: Dispatch<SetStateAction<string>>;
  setChannelTopic: Dispatch<SetStateAction<string>>;
  setCommandAsMessage: Dispatch<SetStateAction<boolean>>;
  setCommandDismissed: Dispatch<SetStateAction<boolean>>;
  setCommandExpanded: Dispatch<SetStateAction<boolean>>;
  setCommandHint: Dispatch<SetStateAction<string | null>>;
  setCommandIndex: Dispatch<SetStateAction<number>>;
  setContextVersion: Dispatch<SetStateAction<number>>;
  setConversationDefaultResponder: Dispatch<SetStateAction<string>>;
  setConversationRouter: Dispatch<SetStateAction<boolean>>;
  setConversationTitle: Dispatch<SetStateAction<string>>;
  setConversationWorktreeProject: Dispatch<SetStateAction<string>>;
  setConversationsOpen: Dispatch<SetStateAction<boolean>>;
  setCreatingChannel: Dispatch<SetStateAction<boolean>>;
  setCreatingConversation: Dispatch<SetStateAction<boolean>>;
  setCreatingTask: Dispatch<SetStateAction<boolean>>;
  setDialogAvatar: Dispatch<SetStateAction<string>>;
  setDialogName: Dispatch<SetStateAction<string>>;
  setDialogRole: Dispatch<SetStateAction<string>>;
  setDialogTopic: Dispatch<SetStateAction<string>>;
  setDraft: Dispatch<SetStateAction<string>>;
  setError: Dispatch<SetStateAction<string | null>>;
  setInspectorTab: Dispatch<SetStateAction<InspectorTab | null>>;
  setLanguageOpen: Dispatch<SetStateAction<boolean>>;
  setLoadAttempt: Dispatch<SetStateAction<number>>;
  setMenu: Dispatch<SetStateAction<MenuState | null>>;
  setModelMenu: Dispatch<SetStateAction<{ x: number; y: number; } | null>>;
  setNotice: Dispatch<SetStateAction<string | null>>;
  setOfflineNoticeDismissed: Dispatch<SetStateAction<Set<string>>>;
  setProfileMenuOpen: Dispatch<SetStateAction<boolean>>;
  setProfileOpen: Dispatch<SetStateAction<boolean>>;
  setQuery: Dispatch<SetStateAction<string>>;
  setRememberMessage: Dispatch<SetStateAction<ChannelMessage | null>>;
  setSession: Dispatch<SetStateAction<ClientSession | null>>;
  setSettingsSection: Dispatch<SetStateAction<SettingsSection>>;
  setSideAnswer: Dispatch<SetStateAction<SideAnswer | null>>;
  setSwitcherOpen: Dispatch<SetStateAction<boolean>>;
  setTaskApproval: Dispatch<SetStateAction<ApprovalLevel>>;
  setTaskAssignee: Dispatch<SetStateAction<string>>;
  setTaskBaseBranch: Dispatch<SetStateAction<string>>;
  setTaskChannel: Dispatch<SetStateAction<string>>;
  setTaskDescription: Dispatch<SetStateAction<string>>;
  setTaskOutput: Dispatch<SetStateAction<string>>;
  setTaskProject: Dispatch<SetStateAction<string>>;
  setTemplateId: Dispatch<SetStateAction<string>>;
  setView: Dispatch<SetStateAction<View>>;
  setWorktreeEnabled: Dispatch<SetStateAction<boolean>>;
  settingsSection: SettingsSection;
  showConversations: boolean;
  showOfflineModelNotice: boolean;
  sideAnswer: SideAnswer | null;
  sideQuestionBusy: boolean;
  startCreatingTask: () => void;
  startTaskForCurrentChannel: () => void;
  stopCurrentTurn: () => Promise<void>;
  stopTurn: (turnId: string) => Promise<void>;
  submitClear: () => Promise<void>;
  submitDelete: () => Promise<void>;
  submitEditAgent: (event: FormEvent<HTMLFormElement>) => Promise<void>;
  submitRename: (event: FormEvent<HTMLFormElement>) => Promise<void>;
  switcherOpen: boolean;
  t: (key: TranslationKey, vars?: TranslationVars | undefined) => string;
  taskApproval: ApprovalLevel;
  taskAssignee: string;
  taskBaseBranch: string;
  taskChannel: string;
  taskDescription: string;
  taskDescriptionRef: RefObject<HTMLTextAreaElement | null>;
  taskInspectorPanel: ReactElement;
  taskOutput: string;
  taskProject: string;
  taskStream: { name: string; channelId: string | null; runId: string | null; agentId: string | null; text: string; reasoning: string; tools: { name: string; running: boolean; }[]; id: string; };
  tasks: Task[];
  templateId: string;
  templates: TemplateDocument[];
  threadRef: RefObject<HTMLElement | null>;
  toggleConversationParticipant: (agentId: string) => void;
  toggleTool: (name: string) => void;
  toolCallDetails: Record<string, ToolCallDetail>;
  unreadSessionCount: number;
  updateConversationOptions: (channel: Channel, autoCompact: boolean, threshold: number) => Promise<void>;
  updateConversationRouting: (channel: Channel, routerEnabled: boolean) => Promise<void>;
  updateConversationSetting: (channel: Channel, change: { routerEnabled?: boolean | undefined; routingMode?: RoutingMode | undefined; mutedParticipants?: string[] | undefined; replyCleanup?: boolean | undefined; worktreeEnabled?: boolean | undefined; worktreeProjectId?: string | null | undefined; }) => Promise<void>;
  updateDefaultResponder: (channel: Channel, agentId: string) => Promise<void>;
  updater: Updater;
  view: View;
  visibleChats: ({ kind: "agent"; agent: AgentProfile; channel: Channel; } | { kind: "channel"; channel: Channel; })[];
  visibleConversations: { channel: Channel; }[];
  waitingAgents: AgentProfile[];
  workspaceMuted: boolean;
  worktreeEnabled: boolean;
}

export type AppSidebarShell = Pick<AppShell, "activeOverviewByChannel" | "agents" | "availableProjects" | "busy" | "channelName" | "channelNameRef" | "channelTopic" | "chatRows" | "conversationDefaultResponder" | "conversationIds" | "conversationRouter" | "conversationRows" | "conversationSummaries" | "conversationTitle" | "conversationWorktreeProject" | "creatingChannel" | "creatingConversation" | "handleCreateChannel" | "handleCreateConversation" | "handleQuit" | "localRuntime" | "moveConversationParticipant" | "normalizedQuery" | "onboardingOpen" | "openBoard" | "openChannel" | "openExternal" | "openMenu" | "openMenuFromButton" | "openMenuFromKey" | "openNewChannel" | "openNewConversation" | "openTask" | "overviewNow" | "pendingReply" | "previewSnippet" | "previews" | "profileMenuOpen" | "query" | "runningTasks" | "selectedId" | "session" | "sessionStatuses" | "setChannelName" | "setChannelTopic" | "setConversationDefaultResponder" | "setConversationRouter" | "setConversationTitle" | "setConversationWorktreeProject" | "setConversationsOpen" | "setCreatingChannel" | "setCreatingConversation" | "setLanguageOpen" | "setProfileMenuOpen" | "setProfileOpen" | "setQuery" | "setSettingsSection" | "setSwitcherOpen" | "setView" | "settingsSection" | "showConversations" | "t" | "toggleConversationParticipant" | "unreadSessionCount" | "updater" | "view" | "visibleChats" | "visibleConversations">;

export type AppChatShell = Pick<AppShell, "acceptArgument" | "acceptCommand" | "acceptMention" | "activeArgumentIndex" | "activeCommandIndex" | "activeMentionIndex" | "agents" | "approvalDetails" | "argumentCandidates" | "availableProjects" | "busy" | "channelApproval" | "channelIsStreaming" | "channelMentionNames" | "channelStreams" | "clearContextForChannel" | "commandAsMessage" | "commandCandidates" | "commandCatalogue" | "commandHint" | "compactChannel" | "composerModelLabel" | "composerModelTitle" | "composerRef" | "composerTarget" | "contextBusy" | "contextOpenSignal" | "conversationContext" | "conversationFull" | "conversationParticipantAvatars" | "conversationParticipantNames" | "conversationParticipants" | "conversationScope" | "defaultResponderName" | "draft" | "endRef" | "handleComposerKeyDown" | "handleDecideApproval" | "inlineApprovalTool" | "inlineApprovals" | "inspectConversationContext" | "localRuntime" | "mentionCandidates" | "messages" | "modelMenu" | "namingAgent" | "offlineNoticeKey" | "openModelMenu" | "openNewChannel" | "openNewConversation" | "projects" | "refreshAgents" | "refreshChannels" | "renderRouteLine" | "renderedMessages" | "selectedAgent" | "selectedChannel" | "selectedId" | "sendCommandDraft" | "sendMessage" | "sending" | "session" | "sessionStatuses" | "setArgumentDismissed" | "setArgumentIndex" | "setChannelApproval" | "setCommandAsMessage" | "setCommandDismissed" | "setCommandExpanded" | "setCommandHint" | "setCommandIndex" | "setContextVersion" | "setDraft" | "setOfflineNoticeDismissed" | "setRememberMessage" | "setSettingsSection" | "setSideAnswer" | "setView" | "showOfflineModelNotice" | "sideAnswer" | "sideQuestionBusy" | "startTaskForCurrentChannel" | "stopCurrentTurn" | "stopTurn" | "t" | "taskStream" | "tasks" | "threadRef" | "toolCallDetails" | "updateConversationOptions" | "updateConversationRouting" | "updateConversationSetting" | "updateDefaultResponder" | "waitingAgents" | "worktreeEnabled">;

export type AppTasksShell = Pick<AppShell, "agents" | "availableProjects" | "busy" | "channels" | "creatingTask" | "handleAddAgents" | "handleCreateTask" | "localRuntime" | "projectBranches" | "projectBranchesBusy" | "setCreatingTask" | "setTaskApproval" | "setTaskAssignee" | "setTaskBaseBranch" | "setTaskChannel" | "setTaskDescription" | "setTaskOutput" | "setTaskProject" | "setTemplateId" | "setView" | "setWorktreeEnabled" | "startCreatingTask" | "t" | "taskApproval" | "taskAssignee" | "taskBaseBranch" | "taskChannel" | "taskDescription" | "taskDescriptionRef" | "taskOutput" | "taskProject" | "templateId" | "templates" | "view" | "worktreeEnabled">;

export type AppOverlaysShell = Pick<AppShell, "agents" | "approvalDetails" | "approvals" | "availableTools" | "busy" | "closeDialog" | "contextInspectorPanel" | "dialog" | "dialogAvatar" | "dialogBusy" | "dialogError" | "dialogName" | "dialogRole" | "dialogTools" | "dialogTopic" | "handleCompleteOnboarding" | "handleDecideApproval" | "inspectorTab" | "instantiateTemplate" | "languageOpen" | "localRuntime" | "menu" | "menuItems" | "modelMenu" | "modelMenuItems" | "onboarding" | "onboardingOpen" | "openTask" | "overview" | "overviewNow" | "pendingReply" | "profileOpen" | "rememberMessage" | "runningTasks" | "selectedChannel" | "selectedChannelLabel" | "selectedId" | "session" | "sessionStatuses" | "setContextVersion" | "setDialogAvatar" | "setDialogName" | "setDialogRole" | "setDialogTopic" | "setInspectorTab" | "setLanguageOpen" | "setMenu" | "setModelMenu" | "setNotice" | "setProfileOpen" | "setRememberMessage" | "setSession" | "setSettingsSection" | "setSwitcherOpen" | "setView" | "submitClear" | "submitDelete" | "submitEditAgent" | "submitRename" | "switcherOpen" | "t" | "taskInspectorPanel" | "tasks" | "templates" | "toggleTool" | "toolCallDetails" | "view">;
