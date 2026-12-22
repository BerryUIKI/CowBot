import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  FormEvent,
  KeyboardEvent as ReactKeyboardEvent,
  MouseEvent as ReactMouseEvent,
} from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { TitleBar } from "./TitleBar";
import Wordmark from "./Wordmark";
import type { InspectorTab } from "./Inspector";
import ContextInspector from "./ContextInspector";
import type { ContextTarget } from "./ContextInspector";
import type { ContextMenuItem } from "./ContextMenu";
import SettingsView from "./SettingsView";
import type { SettingsSection } from "./SettingsView";
import { argumentSuggestions, planCommand } from "./commandActions";
import type { ArgumentSuggestion, CommandAction } from "./commandActions";
import {
  acceptedDraft,
  argumentQuery,
  filterCommands,
  findDraftCommand,
  hasArgumentsAfterCommandToken,
  isCommandDraft,
  loadCommands,
  slashQuery,
} from "./command";
import TaskDetail from "./TaskDetail";
import TaskList from "./TaskList";import type { AssignmentWithEvents, RunWithCalls } from "./TaskDetail";
import SessionBoard from "./SessionBoard";
import {
  addMemoryEntry,
  addProject,
  askSideQuestion,
  archiveTask,
  answerQuestion,
  approveTaskPlan,
  cancelTask,
  cancelTurn,
  clearChannelMessages,
  clearConversationContext,
  compactConversation,
  completeOnboarding,
  createChannel,
  createGroupConversation,
  createTask,
  decideApproval,
  deleteChannel,
  discardTaskWorktree,
  ensureAgentChannels,
  getConversationContext,
  getAppInfo,
  getOnboardingState,
  getSession,
  getTaskWorktree,
  instantiateAgents,
  listAgents,
  listAssignmentEvents,
  listAssignments,
  listAvailableTools,
  listChannels,
  listConversationSummaries,
  listConversationTurns,
  listMessages,
  listProjectBranches,
  listProjects,
  listRunTasks,
  listRuns,
  listTaskOverview,
  listTasks,
  listTemplates,
  listToolCalls,
  getModelSettings,
  getWorkspaceMuted,
  listSessionStatuses,
  markSessionRead,
  markSessionUnread,
  onCowbotEvent,
  onSessionStatus,
  setSessionMuted,
  setWorkspaceMuted,
  onChannelReply,
  onRunFinished,
  onTrayQuitBlocked,
  parseCommand,
  pendingApprovals,
  postMessage,
  quitApp,
  removeProject,
  updateProjectWorktreeConfig,
  renameChannel,
  runTask,
  saveMemoryNote,
  setActiveModel,
  setChannelPinned,
  setTrayLabels,
  unarchiveTask,
  updateAgent,
  updateConversationSettings,
} from "./api";
import type { ChannelReplyFinished } from "./api";
import type { SessionStatus, SessionStatusEvent, SessionStatusView, TurnEvent } from "./types";
import { errorMessage, mayBeOutOfCredit } from "./errors";
import { dayKey } from "./format";
import { useI18n, useT } from "./i18n";
import type {
  AgentProfile,
  Approval,
  ApprovalLevel,
  Channel,
  ChannelMessage,
  ClientSession,
  ConversationContext,
  ConversationSummary,
  ConversationTurn,
  CommandInfo,
  ModelSettings,
  OnboardingState,
  Project,
  ProjectBranches,
  RouteSource,
  RoutingMode,
  SideAnswer,
  Task,
  TaskOverviewEntry,
  TaskWorktree,
  TemplateDocument,
  ToolCallDetail,
  ToolDefinition,
  ApprovalRisk,
} from "./types";
import { approvalLevelLabel, isActiveOverviewStatus } from "./types";
import { useUpdater } from "./updater";

import {
  addressedAgents,
  agentName,
  broadcastNames,
  byRecentActivity,
  plainTextPreview,
  routeSourceLabel,
  senderLabel,
} from "./appHelpers";
import type { DialogState, MenuState, PendingReply, View } from "./appHelpers";

import AppSidebar from "./AppSidebar";
import AppChatView from "./AppChatView";
import AppTasksView from "./AppTasksView";
import AppOverlays from "./AppOverlays";

export default function App() {
  const t = useT();
  const { locale } = useI18n();
  const [view, setView] = useState<View>("chat");
  const [languageOpen, setLanguageOpen] = useState(false);
  const [profileMenuOpen, setProfileMenuOpen] = useState(false);
  /// The account's own profile dialog, opened from the account menu.
  const [profileOpen, setProfileOpen] = useState(false);
  /// The profile (or server workspace) picker, also opened from that menu.
  const [switcherOpen, setSwitcherOpen] = useState(false);
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("model");
  const [session, setSession] = useState<ClientSession | null>(null);
  const [channels, setChannels] = useState<Channel[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [messages, setMessages] = useState<ChannelMessage[]>([]);
  const [previews, setPreviews] = useState<Record<string, ChannelMessage | null>>({});
  const [query, setQuery] = useState("");
  const [tasks, setTasks] = useState<Task[]>([]);
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(null);
  const [taskAssignments, setTaskAssignments] = useState<AssignmentWithEvents[]>([]);
  /** The parked assignment whose answer is being sent (ADR-0086). */
  const [answeringAssignment, setAnsweringAssignment] = useState<string | null>(null);
  const [taskRuns, setTaskRuns] = useState<RunWithCalls[]>([]);
  const [taskRunTasks, setTaskRunTasks] = useState<Task[]>([]);
  const [taskWorktree, setTaskWorktree] = useState<TaskWorktree | null>(null);
  const [agents, setAgents] = useState<AgentProfile[]>([]);
  const [templates, setTemplates] = useState<TemplateDocument[]>([]);
  const [onboarding, setOnboarding] = useState<OnboardingState | null>(null);
  const [approvals, setApprovals] = useState<Approval[]>([]);
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [mentionIndex, setMentionIndex] = useState(0);
  const [mentionDismissed, setMentionDismissed] = useState(false);
  const [commandCatalogue, setCommandCatalogue] = useState<CommandInfo[]>([]);
  const [commandIndex, setCommandIndex] = useState(0);
  const [commandDismissed, setCommandDismissed] = useState(false);
  const [commandHint, setCommandHint] = useState<string | null>(null);
  const [commandExpanded, setCommandExpanded] = useState(false);
  /// Escape on a mistyped command marks this draft to be sent as a message.
  const [commandAsMessage, setCommandAsMessage] = useState(false);
  const [argumentIndex, setArgumentIndex] = useState(0);
  const [argumentDismissed, setArgumentDismissed] = useState(false);
  const [contextOpenSignal, setContextOpenSignal] = useState(0);
  const [sideAnswer, setSideAnswer] = useState<SideAnswer | null>(null);
  const [sideQuestionBusy, setSideQuestionBusy] = useState(false);
  const [pendingReply, setPendingReply] = useState<PendingReply | null>(null);
  /// Agents that have streamed at least one token while `pendingReply` is the
  /// one on screen.
  ///
  /// The typing placeholder belongs to an agent that has not produced anything
  /// yet. A channel reply posts its stored message after the turn's terminal
  /// event, so dropping the live bubble leaves a short gap before the message
  /// appears; showing the dots again in that gap would look like the reply
  /// restarted from nothing.
  const [streamedAgents, setStreamedAgents] = useState<string[]>([]);
  /// Agent id per live turn, written as each `turn_started` arrives. A delta
  /// can land in the same batch as its `turn_started`, before the state above
  /// has re-rendered, and this callback still needs to attribute the text.
  const turnAgentsRef = useRef<Record<string, string | null>>({});
  /// Live turns keyed by turn id: streamed text, tool activity, and channel.
  const [streamingTurns, setStreamingTurns] = useState<
    Record<string, {
      channelId: string | null;
      /// The run a task turn belongs to; null for a chat turn.
      runId: string | null;
      agentId: string | null;
      text: string;
      reasoning: string;
      tools: { name: string; running: boolean }[];
    }>
  >({});
  /// The live state of `streamingTurns`, readable from event callbacks that
  /// were registered once and would otherwise close over a stale copy.
  const streamingTurnsRef = useRef(streamingTurns);
  streamingTurnsRef.current = streamingTurns;
  const [creatingChannel, setCreatingChannel] = useState(false);
  const [channelName, setChannelName] = useState("");
  const [channelTopic, setChannelTopic] = useState("");
  const [creatingConversation, setCreatingConversation] = useState(false);
  const [conversationTitle, setConversationTitle] = useState("");
  const [conversationIds, setConversationIds] = useState<string[]>([]);
  const [conversationDefaultResponder, setConversationDefaultResponder] =
    useState("");
  const [conversationRouter, setConversationRouter] = useState(false);
  const [conversationWorktreeProject, setConversationWorktreeProject] =
    useState("");
  const [conversationSummaries, setConversationSummaries] = useState<
    Record<string, ConversationSummary>
  >({});
  const [conversationTurns, setConversationTurns] = useState<
    Record<string, ConversationTurn>
  >({});
  const [replyOutcomes, setReplyOutcomes] = useState<
    Record<string, ChannelReplyFinished>
  >({});
  const [conversationContext, setConversationContext] =
    useState<ConversationContext | null>(null);
  const [contextTarget, setContextTarget] = useState<ContextTarget | null>(null);
  const [contextBusy, setContextBusy] = useState(false);
  const [contextVersion, setContextVersion] = useState(0);
  const [rememberMessage, setRememberMessage] = useState<ChannelMessage | null>(
    null,
  );
  const [notice, setNotice] = useState<string | null>(null);
  /// Conversations the user dismissed the offline-model reminder in. It is a
  /// per-chat nudge rather than a global setting, so switching to another chat
  /// shows it there while a dismissed chat stays quiet.
  const [offlineNoticeDismissed, setOfflineNoticeDismissed] = useState<
    Set<string>
  >(() => new Set());
  const [creatingTask, setCreatingTask] = useState(false);
  const [taskDescription, setTaskDescription] = useState("");
  const [taskOutput, setTaskOutput] = useState("");
  const [taskAssignee, setTaskAssignee] = useState("");
  const [taskChannel, setTaskChannel] = useState("");
  const [taskApproval, setTaskApproval] = useState<ApprovalLevel>("ask");
  const [worktreeEnabled, setWorktreeEnabled] = useState(false);
  const [taskProject, setTaskProject] = useState("");
  const [taskBaseBranch, setTaskBaseBranch] = useState("");
  /** `server` hides the actions that need this machine (ADR-0053). */
  const [backend, setBackend] = useState<"local" | "server">("local");
  const localRuntime = backend === "local";
  const [projectBranches, setProjectBranches] = useState<ProjectBranches | null>(null);
  const [projectBranchesBusy, setProjectBranchesBusy] = useState(false);
  const [channelApproval, setChannelApproval] = useState<ApprovalLevel>("ask");
  const [templateId, setTemplateId] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [runningTasks, setRunningTasks] = useState<Set<string>>(() => new Set());
  const [loading, setLoading] = useState(true);
  /** Why the last attempt to load the workspace failed, if it did. */
  const [loadError, setLoadError] = useState<string | null>(null);
  /** Bumped by Retry so the initial load runs again. */
  const [loadAttempt, setLoadAttempt] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [menu, setMenu] = useState<MenuState | null>(null);
  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogName, setDialogName] = useState("");
  const [dialogTopic, setDialogTopic] = useState("");
  const [dialogRole, setDialogRole] = useState("");
  const [dialogTools, setDialogTools] = useState<string[]>([]);
  const [dialogAvatar, setDialogAvatar] = useState<string>("");
  const [availableTools, setAvailableTools] = useState<ToolDefinition[]>([]);
  const [toolCallDetails, setToolCallDetails] = useState<Record<string, ToolCallDetail>>({});
  const [approvalDetails, setApprovalDetails] = useState<Record<string, ApprovalRisk>>({});
  const [modelSettings, setModelSettings] = useState<ModelSettings | null>(null);
  const [projects, setProjects] = useState<Project[]>([]);
  const [overview, setOverview] = useState<TaskOverviewEntry[]>([]);
  const [overviewNow, setOverviewNow] = useState(() => Date.now());
  /** Device-local derived status, unread bell, and mute per sidebar session (ADR-0093). */
  const [sessionStatuses, setSessionStatuses] = useState<
    Record<string, SessionStatusView>
  >({});
  const [workspaceMuted, setWorkspaceMutedState] = useState(false);
  const [sessionStatusNow, setSessionStatusNow] = useState(() => Date.now());
  /** A session status stamped locally until the backend's next refresh agrees. */
  const sessionStatusOverrides = useRef<
    Record<string, {
      status?: SessionStatus;
      unread?: boolean;
      muted?: boolean;
    }>
  >({});
  const [inspectorTab, setInspectorTab] = useState<InspectorTab | null>(() => {
    try {
      const stored = window.localStorage.getItem("cowbot.inspector-tab");
      if (
        stored === "approvals" ||
        stored === "background" ||
        stored === "task"
      ) {
        return stored;
      }
      if (stored === "closed") return null;
      if (
        window.localStorage.getItem("cowbot.background-panel") === "open"
      ) {
        return "background";
      }
      return null;
    } catch {
      return null;
    }
  });
  const [conversationsOpen, setConversationsOpen] = useState(() => {
    try {
      return window.localStorage.getItem("cowbot.conversations-open") === "open";
    } catch {
      return false;
    }
  });
  const [modelMenu, setModelMenu] = useState<{ x: number; y: number } | null>(null);  const [dialogError, setDialogError] = useState<string | null>(null);
  const [dialogBusy, setDialogBusy] = useState(false);
  const endRef = useRef<HTMLDivElement | null>(null);
  const threadRef = useRef<HTMLElement | null>(null);
  const channelNameRef = useRef<HTMLInputElement | null>(null);
  const taskDescriptionRef = useRef<HTMLTextAreaElement | null>(null);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);
  const overviewTimer = useRef<number | null>(null);
  const sessionStatusTimer = useRef<number | null>(null);
  const selectedIdRef = useRef<string | null>(null);
  const updater = useUpdater();

  const selectedChannel = useMemo(
    () => channels.find((channel) => channel.id === selectedId) ?? null,
    [channels, selectedId],
  );

  const selectedAgent = useMemo(() => {
    if (!selectedChannel) return null;
    const agentId =
      selectedChannel.kind === "conversation"
        ? conversationContext?.agent_id ?? null
        : selectedChannel.agent_id;
    return agentId ? agents.find((agent) => agent.id === agentId) ?? null : null;
  }, [agents, conversationContext, selectedChannel]);

  /// The built-in assistant is created as CowBot; while its direct conversation
  /// is still empty and the default name is unchanged, the chat offers a naming
  /// card. Renaming removes the condition, so the prompt never returns.
  const namingAgent =
    selectedChannel?.kind === "direct" &&
    selectedAgent &&
    selectedAgent.name === "CowBot"
      ? selectedAgent
      : null;

  const selectedTask = useMemo(
    () => tasks.find((task) => task.id === selectedTaskId) ?? null,
    [tasks, selectedTaskId],
  );

  const selectedChannelLabel = useMemo(() => {
    if (!selectedChannel) return undefined;
    if (selectedChannel.kind === "conversation") return selectedChannel.name;
    if (selectedAgent) return selectedAgent.name;
    return `#${selectedChannel.name}`;
  }, [selectedAgent, selectedChannel]);

  const availableProjects = useMemo(
    () => projects.filter((project) => project.available),
    [projects],
  );

  const onboardingOpen = onboarding !== null && !onboarding.completed;

  const refreshPreviews = useCallback(async (list: Channel[]) => {
    const entries = await Promise.all(
      list.map(async (channel) => {
        try {
          const [message] = await listMessages(channel.id, 1);
          return [channel.id, message ?? null] as const;
        } catch {
          return [channel.id, null] as const;
        }
      }),
    );
    setPreviews(Object.fromEntries(entries));
  }, []);

  const applyChannels = useCallback(
    (next: Channel[], preferredId?: string) => {
      setChannels(next);
      setSelectedId((current) => {
        if (preferredId && next.some((channel) => channel.id === preferredId)) {
          return preferredId;
        }
        if (current && next.some((channel) => channel.id === current)) {
          return current;
        }
        const firstDirect = next.find((channel) => channel.kind === "direct");
        return (firstDirect ?? next[0])?.id ?? null;
      });
      void refreshPreviews(next);
    },
    [refreshPreviews],
  );

  const refreshChannels = useCallback(
    async (preferredId?: string) => {
      applyChannels(await listChannels(), preferredId);
    },
    [applyChannels],
  );

  const refreshMessages = useCallback(async (channelId: string | null) => {
    if (!channelId) {
      setMessages([]);
      return;
    }
    setMessages(await listMessages(channelId));
  }, []);

  const refreshTasks = useCallback(async (preferredId?: string) => {
    const next = await listTasks();
    setTasks(next);
    setSelectedTaskId((current) => {
      if (preferredId && next.some((task) => task.id === preferredId)) {
        return preferredId;
      }
      if (current && next.some((task) => task.id === current)) {
        return current;
      }
      return next[0]?.id ?? null;
    });
  }, []);

  const refreshTaskDetail = useCallback(async (taskId: string | null) => {
    if (!taskId) {
      setTaskAssignments([]);
      setTaskRuns([]);
      setTaskRunTasks([]);
      setTaskWorktree(null);
      return;
    }

    const [assignments, runs, runTasks, worktree] = await Promise.all([
      listAssignments(taskId),
      listRuns(taskId),
      listRunTasks(taskId),
      getTaskWorktree(taskId),
    ]);
    const [assignmentsWithEvents, runsWithCalls] = await Promise.all([
      Promise.all(
        assignments.map(async (assignment) => ({
          assignment,
          events: await listAssignmentEvents(assignment.id),
        })),
      ),
      Promise.all(
        runs.map(async (run) => ({
          run,
          calls: await listToolCalls(run.id),
        })),
      ),
    ]);
    setTaskAssignments(assignmentsWithEvents);
    setTaskRuns(runsWithCalls);
    setTaskRunTasks(runTasks);
    setTaskWorktree(worktree);
  }, []);

  const refreshApprovals = useCallback(async () => {
    setApprovals(await pendingApprovals());
  }, []);

  const refreshAgents = useCallback(async () => {
    setAgents(await listAgents());
  }, []);

  const refreshOverview = useCallback(async () => {
    setOverview(await listTaskOverview());
  }, []);

  const scheduleOverviewRefresh = useCallback(() => {
    if (overviewTimer.current !== null) {
      window.clearTimeout(overviewTimer.current);
    }
    overviewTimer.current = window.setTimeout(() => {
      overviewTimer.current = null;
      refreshOverview().catch((err) => setError(errorMessage(err)));
    }, 250);
  }, [refreshOverview]);

  useEffect(
    () => () => {
      if (overviewTimer.current !== null) {
        window.clearTimeout(overviewTimer.current);
      }
    },
    [],
  );

  useEffect(() => {
    const interval = window.setInterval(
      () => setOverviewNow(Date.now()),
      30_000,
    );
    return () => window.clearInterval(interval);
  }, []);

  // Derived session status is computed from rows the desktop already reads, so
  // a periodic tick re-runs it and lets a "done" session age into "idle" after
  // the grace period (ADR-0093). The clock ticks separately so the glyph and
  // the elapsed hint stay current without a backend round trip.
  useEffect(() => {
    const interval = window.setInterval(
      () => setSessionStatusNow(Date.now()),
      30_000,
    );
    return () => window.clearInterval(interval);
  }, []);

  useEffect(
    () => () => {
      if (sessionStatusTimer.current !== null) {
        window.clearTimeout(sessionStatusTimer.current);
      }
    },
    [],
  );

  const refreshSessionStatuses = useCallback(async () => {
    try {
      const [views, muted] = await Promise.all([
        listSessionStatuses(),
        getWorkspaceMuted(),
      ]);
      setWorkspaceMutedState(muted);
      setSessionStatuses((current) => {
        const next: Record<string, SessionStatusView> = {};
        for (const view of views) {
          const override = sessionStatusOverrides.current[view.channel_id];
          const status = override?.status ?? view.status;
          const unread = override?.unread ?? view.unread;
          const mutedFlag = override?.muted ?? view.muted;
          delete sessionStatusOverrides.current[view.channel_id];
          next[view.channel_id] = {
            ...view,
            status,
            unread: mutedFlag ? false : unread,
            muted: mutedFlag,
          };
        }
        // A channel that vanished from the backend is dropped from the map.
        // Keep an explicit local optimistic value for a new channel that is
        // not in the response yet.
        for (const [channelId, existing] of Object.entries(current)) {
          if (!(channelId in next) && sessionStatusOverrides.current[channelId]) {
            next[channelId] = existing;
          }
        }
        return next;
      });
    } catch (err) {
      setError(errorMessage(err));
    }
  }, []);

  const scheduleSessionStatusRefresh = useCallback(() => {
    if (sessionStatusTimer.current !== null) {
      window.clearTimeout(sessionStatusTimer.current);
    }
    sessionStatusTimer.current = window.setTimeout(() => {
      sessionStatusTimer.current = null;
      refreshSessionStatuses().catch((err) => setError(errorMessage(err)));
    }, 250);
  }, [refreshSessionStatuses]);

  const applySessionStatusEvent = useCallback((event: SessionStatusEvent) => {
    if (!event || typeof event.channel_id !== "string") return;
    if (event.channel_id === "*") {
      if (typeof event.muted === "boolean") {
        setWorkspaceMutedState(event.muted);
        if (event.muted) {
          setSessionStatuses((current) => {
            const next: Record<string, SessionStatusView> = {};
            for (const [id, view] of Object.entries(current)) {
              next[id] = { ...view, muted: true, unread: false };
            }
            return next;
          });
        } else {
          scheduleSessionStatusRefresh();
        }
      }
      return;
    }
    sessionStatusOverrides.current[event.channel_id] = {
      ...sessionStatusOverrides.current[event.channel_id],
      ...(event.status ? { status: event.status } : {}),
      ...(typeof event.unread === "boolean" ? { unread: event.unread } : {}),
      ...(typeof event.muted === "boolean" ? { muted: event.muted } : {}),
    };
    setSessionStatuses((current) => {
      const existing = current[event.channel_id];
      const merged: SessionStatusView = {
        channel_id: event.channel_id,
        status: event.status ?? existing?.status ?? "idle",
        unread:
          event.muted === true
            ? false
            : (event.unread ?? existing?.unread ?? false),
        muted: event.muted ?? existing?.muted ?? false,
        updated_at:
          event.status || typeof event.unread === "boolean"
            ? new Date().toISOString()
            : (existing?.updated_at ?? new Date().toISOString()),
      };
      if (event.muted === true) merged.unread = false;
      return { ...current, [event.channel_id]: merged };
    });
  }, [scheduleSessionStatusRefresh]);

  useEffect(() => {
    try {
      window.localStorage.setItem(
        "cowbot.inspector-tab",
        inspectorTab ?? "closed",
      );
      window.localStorage.removeItem("cowbot.background-panel");
    } catch {
      // Storage can be unavailable in restricted webviews; the panel still works.
    }
  }, [inspectorTab]);

  useEffect(() => {
    try {
      window.localStorage.setItem(
        "cowbot.conversations-open",
        conversationsOpen ? "open" : "closed",
      );
    } catch {
      // Storage can be unavailable in restricted webviews; the section still works.
    }
  }, [conversationsOpen]);

  useEffect(() => {
    let cancelled = false;

    setLoading(true);
    (async () => {
      try {
        const [
          nextSession,
          nextChannels,
          nextTasks,
          nextApprovals,
          nextAgents,
          nextTemplates,
          nextOnboarding,
          nextProjects,
          nextOverview,
          nextSummaries,
          nextAppInfo,
          nextStatuses,
          nextWorkspaceMuted,
        ] = await Promise.all([
          getSession(),
          ensureAgentChannels(),
          listTasks(),
          pendingApprovals(),
          listAgents(),
          listTemplates(),
          getOnboardingState(),
          listProjects(),
          listTaskOverview(),
          listConversationSummaries(),
          getAppInfo(),
          listSessionStatuses(),
          getWorkspaceMuted(),
        ]);
        if (cancelled) return;
        setBackend(nextAppInfo.backend);
        setSession(nextSession);
        applyChannels(nextChannels);
        setTasks(nextTasks);
        setSelectedTaskId(nextTasks[0]?.id ?? null);
        setApprovals(nextApprovals);
        setAgents(nextAgents);
        setTemplates(nextTemplates);
        setOnboarding(nextOnboarding);
        setProjects(nextProjects);
        setOverview(nextOverview);
        setWorkspaceMutedState(nextWorkspaceMuted);
        setSessionStatuses(
          Object.fromEntries(
            nextStatuses.map((view) => [view.channel_id, view]),
          ),
        );
        setConversationSummaries(
          Object.fromEntries(
            nextSummaries.map((summary) => [summary.channel.id, summary]),
          ),
        );
        setLoadError(null);
      } catch (err) {
        if (!cancelled) setLoadError(errorMessage(err));
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [applyChannels, loadAttempt]);

  useEffect(() => {
    refreshMessages(selectedId).catch((err) => setError(errorMessage(err)));
  }, [refreshMessages, selectedId]);

  // A reply seen in the open chat is read (ADR-0093): clear the unread bell
  // once its message has reached the timeline. A hidden window keeps the bell
  // until the user actually looks at it.
  const [windowLooking, setWindowLooking] = useState(
    () => document.visibilityState === "visible" && document.hasFocus(),
  );

  useEffect(() => {
    selectedIdRef.current = selectedId;
  }, [selectedId]);

  useEffect(() => {
    const update = () =>
      setWindowLooking(
        document.visibilityState === "visible" && document.hasFocus(),
      );
    update();
    window.addEventListener("focus", update);
    window.addEventListener("blur", update);
    document.addEventListener("visibilitychange", update);
    return () => {
      window.removeEventListener("focus", update);
      window.removeEventListener("blur", update);
      document.removeEventListener("visibilitychange", update);
    };
  }, []);

  useEffect(() => {
    if (!windowLooking || view !== "chat" || !selectedId) return;
    const newest = messages[messages.length - 1];
    if (!newest || newest.sender.type !== "Agent") return;
    const current = sessionStatuses[selectedId];
    if (!current || !current.unread) return;
    let cancelled = false;
    markSessionRead(selectedId)
      .then(() => {
        if (cancelled) return;
        sessionStatusOverrides.current[selectedId] = {
          ...sessionStatusOverrides.current[selectedId],
          unread: false,
        };
        setSessionStatuses((statuses) => {
          const existing = statuses[selectedId];
          if (!existing) return statuses;
          return {
            ...statuses,
            [selectedId]: { ...existing, unread: false },
          };
        });
      })
      .catch((err) => {
        if (!cancelled) setError(errorMessage(err));
      });
    return () => {
      cancelled = true;
    };
  }, [windowLooking, view, selectedId, messages, sessionStatuses]);

  useEffect(() => {
    if (!selectedChannel || selectedChannel.kind !== "conversation") {
      setConversationContext(null);
      return;
    }
    let cancelled = false;
    getConversationContext(selectedChannel.id)
      .then((context) => {
        if (!cancelled) setConversationContext(context);
      })
      .catch((err) => {
        if (!cancelled) setError(errorMessage(err));
      });
    return () => {
      cancelled = true;
    };
  }, [contextVersion, selectedChannel, view]);

  // A preview belongs to one conversation; switching chats clears it so the
  // inspector never shows another conversation's request.
  useEffect(() => {
    setContextTarget(null);
  }, [selectedId]);

  useEffect(() => {
    refreshTaskDetail(selectedTaskId).catch((err) => setError(errorMessage(err)));
  }, [refreshTaskDetail, selectedTaskId]);

  useEffect(() => {
    if (!selectedChannel || selectedChannel.kind !== "conversation") {
      setConversationTurns({});
      return;
    }
    let cancelled = false;
    listConversationTurns(selectedChannel.id, 100)
      .then((turns) => {
        if (!cancelled) {
          setConversationTurns(
            Object.fromEntries(turns.map((turn) => [turn.message_id, turn])),
          );
        }
      })
      .catch(() => {
        // Route details are supplementary; the thread still renders.
      });
    return () => {
      cancelled = true;
    };
  }, [contextVersion, selectedChannel]);

  useEffect(() => {
    if (conversationIds.length === 0) {
      if (conversationDefaultResponder) setConversationDefaultResponder("");
      return;
    }
    if (conversationIds.includes(conversationDefaultResponder)) return;
    const selected = conversationIds
      .map((id) => agents.find((agent) => agent.id === id) ?? null)
      .filter((agent): agent is AgentProfile => agent !== null);
    const preferred =
      selected.find((agent) =>
        ["main", "cowbot"].includes(agent.name.toLowerCase()),
      ) ?? selected[0];
    setConversationDefaultResponder(preferred?.id ?? "");
  }, [agents, conversationDefaultResponder, conversationIds]);

  useEffect(() => {
    if (!taskAssignee && agents.length > 0) setTaskAssignee(agents[0].id);
  }, [agents, taskAssignee]);

  useEffect(() => {
    if (!templateId && templates.length > 0) setTemplateId(templates[0].id);
  }, [templates, templateId]);

  // The catalogue is fetched once per session. If it fails, slash mode stays
  // off and drafts are sent as ordinary messages; the failure is reported once.
  // A side answer belongs to one chat, so switching chats drops it: nothing
  // about the exchange was persisted, and showing it elsewhere would imply it
  // had been.
  useEffect(() => {
    setSideAnswer(null);
  }, [selectedChannel?.id]);

  useEffect(() => {
    let cancelled = false;
    loadCommands()
      .then((catalogue) => {
        if (!cancelled) setCommandCatalogue(catalogue);
      })
      .catch((err: unknown) => {
        if (cancelled) return;
        setNotice(
          t("app.notice.slashUnavailable", { detail: errorMessage(err) }),
        );
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!creatingTask || !worktreeEnabled) return;
    if (!taskProject && availableProjects.length > 0) {
      setTaskProject(availableProjects[0].id);
    }
  }, [availableProjects, creatingTask, taskProject, worktreeEnabled]);

  useEffect(() => {
    if (!worktreeEnabled || !taskProject) {
      setProjectBranches(null);
      return;
    }
    let cancelled = false;
    setProjectBranchesBusy(true);
    listProjectBranches(taskProject)
      .then((listing) => {
        if (cancelled) return;
        setProjectBranches(listing);
        setTaskBaseBranch((current) =>
          listing.branches.includes(current)
            ? current
            : listing.current ?? listing.branches[0] ?? "",
        );
      })
      .catch((err) => {
        if (!cancelled) setError(errorMessage(err));
      })
      .finally(() => {
        if (!cancelled) setProjectBranchesBusy(false);
      });
    return () => {
      cancelled = true;
    };
  }, [taskProject, worktreeEnabled]);

  useEffect(() => {
    listAvailableTools()
      .then((tools) =>
        setAvailableTools(
          [...tools].sort((left, right) => left.name.localeCompare(right.name)),
        ),
      )
      .catch((err) => setError(errorMessage(err)));
  }, []);

  useEffect(() => {
    if (view !== "chat") return;
    let cancelled = false;
    getModelSettings()
      .then((settings) => {
        if (!cancelled) setModelSettings(settings);
      })
      .catch((err) => {
        if (!cancelled) setError(errorMessage(err));
      });
    return () => {
      cancelled = true;
    };
  }, [view, loadAttempt]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    onCowbotEvent((event) => {
      const type = event.payload.type;
      if (type === "Turn") {
        const turn = event.payload.payload as TurnEvent | undefined;
        if (turn) handleTurnEvent(turn);
      }
      if (
        type === "TaskCreated" ||
        type === "TaskUpdated" ||
        type === "TaskAssigned" ||
        type === "TaskCompleted" ||
        type === "TaskFailed" ||
        type === "AssignmentUpdated" ||
        type === "WorktreeUpdated" ||
        type === "ToolCallRequested" ||
        type === "ToolCallExecuted"
      ) {
        scheduleOverviewRefresh();
      }
      if (
        type === "TaskCreated" ||
        type === "TaskUpdated" ||
        type === "TaskAssigned" ||
        type === "TaskCompleted" ||
        type === "TaskFailed" ||
        type === "AssignmentUpdated"
      ) {
        scheduleSessionStatusRefresh();
      }
      if (type === "ChannelCreated") {
        const channel = event.payload.payload as Channel | undefined;
        if (channel?.agent_id) {
          refreshAgents().catch((err) => setError(errorMessage(err)));
        }
        refreshChannels().catch((err) => setError(errorMessage(err)));
      }
      if (type === "ChannelUpdated" || type === "ChannelDeleted") {
        refreshChannels().catch((err) => setError(errorMessage(err)));
        scheduleSessionStatusRefresh();
      }
      if (type === "AgentUpdated") {
        refreshAgents().catch((err) => setError(errorMessage(err)));
        refreshChannels().catch((err) => setError(errorMessage(err)));
      }
      if (type === "ToolCallRequested") {
        const payload = event.payload.payload as
          | { call?: { id?: string; name?: string; arguments?: unknown } }
          | undefined;
        const call = payload?.call;
        if (call?.id && call.name) {
          setToolCallDetails((current) => ({
            ...current,
            [call.id as string]: { name: call.name as string, arguments: call.arguments },
          }));
        }
      }
      if (type === "ApprovalRequested") {
        const payload = event.payload.payload as
          | {
              approval?: { id?: string };
              risk?: string;
              reason?: string;
              rule?: { rule_id?: string; description?: string; decision?: string } | null;
            }
          | undefined;
        const approval = payload?.approval;
        if (approval?.id) {
          setApprovalDetails((current) => ({
            ...current,
            [approval.id as string]: {
              risk: payload?.risk ?? "unknown",
              reason: payload?.reason ?? "",
              rule:
                payload?.rule && payload.rule.description
                  ? {
                      rule_id: payload.rule.rule_id ?? "",
                      description: payload.rule.description,
                      decision:
                        (payload.rule.decision as
                          | "allow"
                          | "ask"
                          | "deny") ?? "ask",
                    }
                  : null,
            },
          }));
        }
      }
      if (type === "MessagePosted") {
        const message = event.payload.payload as ChannelMessage | undefined;
        if (message && typeof message.channel_id === "string") {
          setPreviews((current) => ({ ...current, [message.channel_id]: message }));
        }
        setContextVersion((version) => version + 1);
        refreshMessages(selectedId).catch((err) => setError(errorMessage(err)));
        scheduleSessionStatusRefresh();
      }
      if (type === "ChannelCleared") {
        // Another client cleared the history; the timeline must not keep
        // showing messages that no longer exist.
        const cleared = event.payload.payload as { channel_id?: string } | undefined;
        const clearedChannelId = cleared?.channel_id;
        if (clearedChannelId) {
          setPreviews((current) => {
            if (!(clearedChannelId in current)) return current;
            const next = { ...current };
            delete next[clearedChannelId];
            return next;
          });
        }
        setContextVersion((version) => version + 1);
        refreshMessages(selectedId).catch((err) => setError(errorMessage(err)));
      }
      if (
        type === "TaskCreated" ||
        type === "TaskUpdated" ||
        type === "TaskAssigned" ||
        type === "TaskCompleted" ||
        type === "TaskFailed" ||
        type === "AssignmentUpdated" ||
        type === "WorktreeUpdated"
      ) {
        refreshTasks().catch((err) => setError(errorMessage(err)));
        if (selectedTaskId) {
          refreshTaskDetail(selectedTaskId).catch((err) => setError(errorMessage(err)));
        }
      }
      if (type === "ApprovalRequested" || type === "ApprovalDecided") {
        refreshApprovals().catch((err) => setError(errorMessage(err)));
        scheduleSessionStatusRefresh();
      }
      if (type === "StreamResumed") {
        // The server socket was reconnecting (ADR-0053): whatever happened in
        // between was not delivered, so reload everything this screen keeps
        // live rather than trusting a stale timeline.
        refreshChannels().catch((err) => setError(errorMessage(err)));
        refreshAgents().catch((err) => setError(errorMessage(err)));
        refreshTasks().catch((err) => setError(errorMessage(err)));
        refreshApprovals().catch((err) => setError(errorMessage(err)));
        refreshMessages(selectedId).catch((err) => setError(errorMessage(err)));
        scheduleOverviewRefresh();
        scheduleSessionStatusRefresh();
        setContextVersion((version) => version + 1);
      }
      if (type === "SystemNotice") {
        // The server writes these when a live stream falls behind or a session
        // is no longer valid; both are worth showing without a reload.
        const notice = event.payload.payload as { message?: string } | undefined;
        if (notice?.message) setNotice(notice.message);
      }
    })
      .then((stop) => {
        if (cancelled) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch((err) => setError(errorMessage(err)));

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [
    refreshAgents,
    refreshApprovals,
    refreshChannels,
    refreshMessages,
    refreshTaskDetail,
    refreshTasks,
    scheduleOverviewRefresh,
    scheduleSessionStatusRefresh,
    selectedId,
    selectedTaskId,
  ]);

  // Live partial status updates from the shell's notifier (ADR-0093): a turn
  // started, an approval asked, a reply posted, or a mute changed while the
  // window is open.
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    onSessionStatus((event) => applySessionStatusEvent(event))
      .then((stop) => {
        if (cancelled) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch((err) => setError(errorMessage(err)));
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [applySessionStatusEvent]);

  // The shell owns the tray menu but not the interface language, so the labels
  // are pushed whenever the language changes (ADR-0064).
  useEffect(() => {
    setTrayLabels(t("tray.open"), t("tray.quit")).catch(() => {
      // A tray that could not be built stays English; nothing to report.
    });
  }, [locale, t]);

  // A tray Quit while work is running is refused and brings the window back.
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    onTrayQuitBlocked(() => {
      setNotice(t("app.notice.quitBlocked"));
      refreshApprovals().catch((err) => setError(errorMessage(err)));
      scheduleOverviewRefresh();
    })
      .then((stop) => {
        if (cancelled) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch(() => {
        // Without the event the tray still refuses to quit; only the reason is
        // missing, which is not worth an error banner.
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [refreshApprovals, scheduleOverviewRefresh, t]);

  // Work continues while the window is hidden, and the events that describe it
  // are still delivered. Re-read the two views that summarise it when the
  // window comes back, in case a delivery was dropped while it was away.
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    getCurrentWindow()
      .onFocusChanged(({ payload: focused }) => {
        if (!focused) return;
        refreshApprovals().catch((err) => setError(errorMessage(err)));
        scheduleOverviewRefresh();
      })
      .then((stop) => {
        if (cancelled) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch(() => {
        // Focus events are a freshness nicety; the event stream already works.
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [refreshApprovals, scheduleOverviewRefresh]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    onRunFinished((event) => {
      setRunningTasks((current) => {
        const next = new Set(current);
        next.delete(event.task_id);
        return next;
      });
      if (!event.ok && event.error) {
        setError(event.error);
      }
      refreshTasks().catch((err) => setError(errorMessage(err)));
      if (selectedTaskId) {
        refreshTaskDetail(selectedTaskId).catch((err) => setError(errorMessage(err)));
      }
    })
      .then((stop) => {
        if (cancelled) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch((err) => setError(errorMessage(err)));

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [refreshTaskDetail, refreshTasks, selectedTaskId]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    onChannelReply((event) => {
      setPendingReply((current) =>
        current && current.messageId === event.message_id ? null : current,
      );
      setStreamedAgents([]);
      setReplyOutcomes((current) => ({
        ...current,
        [event.message_id]: event,
      }));
      if (event.error) {
        setError(event.error);
      }
      setContextVersion((version) => version + 1);
      refreshMessages(selectedId).catch((err) => setError(errorMessage(err)));
    })
      .then((stop) => {
        if (cancelled) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch((err) => setError(errorMessage(err)));

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [refreshMessages, selectedId]);

  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [messages, pendingReply]);

  // Streaming text, approval cards, and late-loading images all grow the
  // thread without changing `messages`, so follow the content height itself.
  // A reader who scrolled up keeps their place until they return to the end.
  useEffect(() => {
    const thread = threadRef.current;
    if (!thread) return;
    const follow = () => {
      const distance =
        thread.scrollHeight - thread.scrollTop - thread.clientHeight;
      if (distance < 120) endRef.current?.scrollIntoView({ block: "end" });
    };
    const observer = new ResizeObserver(follow);
    for (const child of Array.from(thread.children)) observer.observe(child);
    return () => observer.disconnect();
  }, [selectedId, messages.length]);

  useEffect(() => {
    const composer = composerRef.current;
    if (!composer) return;
    composer.style.height = "auto";
    composer.style.height = `${Math.min(composer.scrollHeight, 160)}px`;
  }, [draft, selectedId]);

  useEffect(() => {
    if (creatingChannel) channelNameRef.current?.focus();
  }, [creatingChannel]);

  useEffect(() => {
    if (creatingTask) taskDescriptionRef.current?.focus();
  }, [creatingTask]);

  const agentRows = useMemo(() => {
    const rows = agents
      .map((agent) => ({
        agent,
        channel:
          channels.find(
            (channel) => channel.kind === "direct" && channel.agent_id === agent.id,
          ) ?? null,
      }))
      .filter(
        (row): row is { agent: AgentProfile; channel: Channel } => row.channel !== null,
      );
    return rows.sort((left, right) => byRecentActivity(left, right, previews));
  }, [agents, channels, previews]);

  const conversationRows = useMemo(() => {
    return channels
      .filter((channel) => channel.kind === "conversation")
      .map((channel) => ({ channel }))
      .sort((left, right) => byRecentActivity(left, right, previews));
  }, [channels, previews]);

  const groupChannels = useMemo(() => {
    return channels
      .filter((channel) => channel.kind === "channel")
      .map((channel) => ({ channel }))
      .sort((left, right) => byRecentActivity(left, right, previews));
  }, [channels, previews]);

  const activeOverviewCount = useMemo(
    () => overview.filter((entry) => isActiveOverviewStatus(entry.status)).length,
    [overview],
  );

  const activeOverviewByChannel = useMemo(() => {
    const byChannel = new Map<string, TaskOverviewEntry[]>();
    for (const entry of overview) {
      if (!entry.channel_id || !isActiveOverviewStatus(entry.status)) continue;
      const entries = byChannel.get(entry.channel_id) ?? [];
      if (entries.length < 2) entries.push(entry);
      byChannel.set(entry.channel_id, entries);
    }
    return byChannel;
  }, [overview]);

  const normalizedQuery = query.trim().toLowerCase();

  const unreadSessionCount = useMemo(
    () =>
      Object.values(sessionStatuses).filter(
        (status) => status.unread && !status.muted,
      ).length,
    [sessionStatuses],
  );

  const boardRows = useMemo(() => {
    return channels
      .map((channel) => {
        const view = sessionStatuses[channel.id];
        if (!view) return null;
        const agent =
          channel.kind === "direct"
            ? agents.find((candidate) => candidate.id === channel.agent_id)
            : null;
        const name =
          channel.kind === "conversation"
            ? channel.name
            : agent
              ? agent.name
              : `#${channel.name}`;
        return { channel, name, view };
      })
      .filter((row): row is NonNullable<typeof row> => row !== null)
      .sort((left, right) => {
        const rank = (status: SessionStatus) =>
          status === "needs_you"
            ? 0
            : status === "working"
              ? 1
              : status === "blocked"
                ? 2
                : status === "done"
                  ? 3
                  : 4;
        const byStatus = rank(left.view.status) - rank(right.view.status);
        if (byStatus !== 0) return byStatus;
        return (right.view.unread ? 1 : 0) - (left.view.unread ? 1 : 0);
      });
  }, [agents, channels, sessionStatuses]);

  const chatRows = useMemo(
    () =>
      [
        ...agentRows.map((row) => ({ ...row, kind: "agent" as const })),
        ...groupChannels.map((row) => ({ ...row, kind: "channel" as const })),
      ].sort((left, right) => byRecentActivity(left, right, previews)),
    [agentRows, groupChannels, previews],
  );

  const visibleChats = useMemo(
    () =>
      normalizedQuery
        ? chatRows.filter((row) =>
            (row.kind === "agent" ? row.agent.name : row.channel.name)
              .toLowerCase()
              .includes(normalizedQuery),
          )
        : chatRows,
    [chatRows, normalizedQuery],
  );

  const visibleConversations = useMemo(
    () =>
      normalizedQuery
        ? conversationRows.filter((row) =>
            row.channel.name.toLowerCase().includes(normalizedQuery),
          )
        : conversationRows,
    [conversationRows, normalizedQuery],
  );

  const showConversations =
    conversationsOpen ||
    creatingConversation ||
    selectedChannel?.kind === "conversation" ||
    (normalizedQuery.length > 0 && visibleConversations.length > 0);

  const channelMentionNames = useMemo(() => {
    const seen = new Set<string>();
    return agents.filter((agent) => {
      const key = agent.name.toLowerCase();
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  }, [agents]);

  const conversationParticipants = conversationContext?.participants ?? [];

  // Tasks the selected chat is running, for `/stop`. Conversation turns are
  // tasks too, so they are cancelled alongside user tasks.
  const runningTaskIds = useMemo(
    () =>
      tasks
        .filter(
          (task) =>
            task.channel_id === selectedChannel?.id &&
            (task.status === "pending" || task.status === "in_progress"),
        )
        .map((task) => task.id),
    [selectedChannel?.id, tasks],
  );

  const mentionQuery = useMemo(() => {
    const match = draft.match(/(?:^|\s)@([\p{L}\p{N}_-]*)$/u);
    return match ? match[1] : null;
  }, [draft]);

  const commandQuery = useMemo(() => slashQuery(draft), [draft]);

  const commandCandidates = useMemo(() => {
    if (commandQuery === null || commandDismissed) return [];
    // `/help` expands the menu to the whole catalogue regardless of the query.
    if (commandExpanded) return commandCatalogue;
    return filterCommands(commandCatalogue, commandQuery);
  }, [commandCatalogue, commandDismissed, commandExpanded, commandQuery]);

  /// The state the command planner and the argument completion read.
  const commandTargets = useMemo(
    () => ({
      channel: selectedChannel,
      participants: conversationParticipants.map((participant) => ({
        agentId: participant.agent_id,
        name: participant.agent_name,
      })),
      providers: (modelSettings?.providers ?? []).map((provider) => ({
        id: provider.id,
        name: provider.name,
        active: provider.active,
        model: provider.model,
        models: provider.models,
      })),
      approval: channelApproval,
    }),
    [channelApproval, conversationParticipants, modelSettings, selectedChannel],
  );

  const argumentDraft = useMemo(
    () => argumentQuery(draft, commandCatalogue),
    [commandCatalogue, draft],
  );

  const argumentCandidates = useMemo(() => {
    if (!argumentDraft || argumentDismissed) return [];
    return argumentSuggestions(
      argumentDraft.command.name,
      argumentDraft.query,
      commandTargets,
    );
  }, [argumentDismissed, argumentDraft, commandTargets]);

  const activeArgumentIndex = Math.min(
    argumentIndex,
    Math.max(0, argumentCandidates.length - 1),
  );

  const activeCommandIndex = Math.min(
    commandIndex,
    Math.max(0, commandCandidates.length - 1),
  );

  const mentionCandidates = useMemo(() => {
    if (mentionQuery === null || mentionDismissed) return [];
    if (!selectedChannel || selectedChannel.kind === "direct") return [];

    const pool: { key: string; name: string; broadcast: boolean }[] = [];
    if (selectedChannel.kind === "conversation" && conversationParticipants.length > 0) {
      for (const participant of conversationParticipants) {
        pool.push({
          key: `agent-${participant.agent_id}`,
          name: participant.agent_name,
          broadcast: false,
        });
      }
    } else if (selectedChannel.kind === "conversation") {
      for (const agent of agents) {
        pool.push({ key: `agent-${agent.id}`, name: agent.name, broadcast: false });
      }
    } else {
      for (const agent of channelMentionNames) {
        pool.push({ key: `agent-${agent.id}`, name: agent.name, broadcast: false });
      }
    }

    const allowBroadcast =
      selectedChannel.kind === "channel" ||
      (selectedChannel.kind === "conversation" &&
        conversationParticipants.length > 1);
    if (allowBroadcast) {
      for (const name of broadcastNames) {
        pool.push({ key: `broadcast-${name}`, name, broadcast: true });
      }
    }

    const query = mentionQuery.toLowerCase();
    const seen = new Set<string>();
    return pool
      .filter((candidate) => {
        const key = candidate.name.toLowerCase();
        if (seen.has(key) || !key.startsWith(query)) return false;
        seen.add(key);
        return true;
      })
      .slice(0, 6);
  }, [
    agents,
    channelMentionNames,
    conversationParticipants,
    mentionDismissed,
    mentionQuery,
    selectedChannel,
  ]);

  const activeMentionIndex = Math.min(
    mentionIndex,
    Math.max(0, mentionCandidates.length - 1),
  );

  useEffect(() => {
    setMentionDismissed(false);
    setMentionIndex(0);
  }, [mentionQuery]);

  const replyingHere = pendingReply !== null && pendingReply.channelId === selectedId;
  /// Live turns streaming into the selected channel, oldest first.
  const channelStreams = Object.entries(streamingTurns)
    .filter(([, turn]) => selectedId && turn.channelId === selectedId)
    .map(([id, turn]) => ({
      id,
      ...turn,
      name:
        agents.find((candidate) => candidate.id === turn.agentId)?.name ?? t("app.sender.agentFallback"),
    }));
  /// Participants still waiting for their first token. An agent that is
  /// already streaming gets a bubble below, and one that has already streamed
  /// is waiting for its stored message, so neither should show the dots.
  const waitingAgents =
    replyingHere && pendingReply
      ? pendingReply.agents.filter(
          (agent) =>
            !streamedAgents.includes(agent.id) &&
            !channelStreams.some((turn) => turn.agentId === agent.id),
        )
      : [];
  const channelIsStreaming = channelStreams.length > 0;
  /// A task run's turn streams to no chat, so the composer names it instead of
  /// letting it run invisibly; a task turn is the only one with a run id.
  /// It only claims the composer when it runs the agent this chat talks to —
  /// an unrelated background task must not turn the send button into a stop.
  const composerAgentId = selectedAgent?.id ?? null;
  const taskStream = Object.entries(streamingTurns)
    .filter(
      ([, turn]) =>
        turn.channelId === null &&
        turn.runId !== null &&
        composerAgentId !== null &&
        turn.agentId === composerAgentId,
    )
    .map(([id, turn]) => ({
      id,
      ...turn,
      name:
        agents.find((candidate) => candidate.id === turn.agentId)?.name ?? t("app.sender.agentFallback"),
    }))[0];
  const conversationParticipantNames = conversationParticipants.map(
    (participant) => participant.agent_name,
  );
  // The same order as the names above, so `GroupAvatar` can pair them.
  const conversationParticipantAvatars = conversationParticipants.map(
    (participant) =>
      agents.find((agent) => agent.id === participant.agent_id)?.avatar ?? "",
  );
  const defaultResponderName =
    conversationParticipants.find(
      (participant) =>
        participant.agent_id === conversationContext?.default_responder,
    )?.agent_name ?? null;
  const conversationFull =
    selectedChannel?.kind === "conversation" &&
    conversationParticipants.length <= 1 &&
    conversationContext?.state === "full";

  const inlineApprovals = useMemo(
    () =>
      approvals.filter(
        (approval) =>
          tasks.find((task) => task.id === approval.task_id)?.channel_id ===
          selectedId,
      ),
    [approvals, selectedId, tasks],
  );
  const inlineApprovalTool =
    inlineApprovals.length > 0
      ? toolCallDetails[inlineApprovals[0].tool_call_id]?.name
      : null;

  async function handleCreateChannel(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = channelName.trim();
    const topic = channelTopic.trim();
    if (!name) return;

    setError(null);
    try {
      const channel = await createChannel(name, topic);
      setCreatingChannel(false);
      setChannelName("");
      setChannelTopic("");
      setView("chat");
      await refreshChannels(channel.id);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  function openNewConversation() {
    setView("chat");
    setConversationsOpen(true);
    setCreatingConversation(true);
    setError(null);
    if (conversationIds.length === 0 && agents.length > 0) {
      setConversationIds([agents[0].id]);
    }
  }

  function toggleConversationParticipant(agentId: string) {
    setConversationIds((current) => {
      if (current.includes(agentId)) {
        return current.filter((id) => id !== agentId);
      }
      if (current.length >= 8) return current;
      return [...current, agentId];
    });
  }

  function moveConversationParticipant(agentId: string, delta: number) {
    setConversationIds((current) => {
      const index = current.indexOf(agentId);
      const next = index + delta;
      if (index < 0 || next < 0 || next >= current.length) return current;
      const reordered = [...current];
      [reordered[index], reordered[next]] = [reordered[next], reordered[index]];
      return reordered;
    });
  }

  async function handleCreateConversation(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const participants = conversationIds.filter((id) =>
      agents.some((agent) => agent.id === id),
    );
    if (participants.length === 0) return;

    setBusy("create-conversation");
    setError(null);
    try {
      const group = participants.length > 1;
      const channel = await createGroupConversation(
        conversationTitle.trim() || null,
        participants,
        group ? conversationRouter : false,
        group ? conversationDefaultResponder || null : null,
        localRuntime && conversationWorktreeProject
          ? conversationWorktreeProject
          : null,
      );
      setCreatingConversation(false);
      setConversationTitle("");
      setConversationIds([]);
      setConversationRouter(false);
      setConversationDefaultResponder("");
      setConversationWorktreeProject("");
      await refreshChannels(channel.id);
      setContextVersion((version) => version + 1);
      listConversationSummaries()
        .then((summaries) =>
          setConversationSummaries(
            Object.fromEntries(
              summaries.map((summary) => [summary.channel.id, summary]),
            ),
          ),
        )
        .catch(() => {
          // Sidebar avatars fall back to channel avatars.
        });
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function compactChannel(channel: Channel, agentId?: string) {
    setContextBusy(true);
    setError(null);
    try {
      const outcome = await compactConversation(channel.id, agentId);
      setNotice(
        outcome.compacted
          ? t(
              outcome.summarized_entries === 1
                ? "app.notice.compactedOne"
                : "app.notice.compactedOther",
              {
                count: outcome.summarized_entries,
                before: outcome.tokens_before,
                after: outcome.tokens_after,
              },
            )
          : outcome.reason ??
              (outcome.in_progress
                ? t("app.notice.compactionRunning")
                : t("app.notice.nothingToCompact")),
      );
      setContextVersion((version) => version + 1);
      await refreshMessages(channel.id);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setContextBusy(false);
    }
  }

  async function clearContextForChannel(channel: Channel, agentId?: string) {
    const target = agentId
      ? t("app.contextTarget.participant")
      : t("app.contextTarget.conversation");
    if (!window.confirm(t("app.confirm.clearContext", { target }))) {
      return;
    }

    setContextBusy(true);
    setError(null);
    try {
      const cleared = await clearConversationContext(channel.id, agentId);
      setNotice(
        cleared > 0
          ? t(
              cleared === 1
                ? "app.notice.clearedOne"
                : "app.notice.clearedOther",
              { count: cleared },
            )
          : t("app.notice.contextAlreadyEmpty"),
      );
      setContextVersion((version) => version + 1);
      await refreshMessages(channel.id);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setContextBusy(false);
    }
  }

  async function updateConversationOptions(
    channel: Channel,
    autoCompact: boolean,
    threshold: number,
  ) {
    setError(null);
    try {
      const context = await updateConversationSettings(
        channel.id,
        autoCompact,
        threshold,
      );
      setConversationContext(context);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function updateConversationRouting(
    channel: Channel,
    routerEnabled: boolean,
  ) {
    await updateConversationSetting(channel, { routerEnabled });
  }

  /// Change one routing or worktree setting and keep the rest as they are.
  async function updateConversationSetting(
    channel: Channel,
    change: {
      routerEnabled?: boolean;
      routingMode?: RoutingMode;
      mutedParticipants?: string[];
      replyCleanup?: boolean;
      worktreeEnabled?: boolean;
      worktreeProjectId?: string | null;
    },
  ) {
    setError(null);
    try {
      const context = await updateConversationSettings(
        channel.id,
        conversationContext?.auto_compact ?? false,
        conversationContext?.compact_threshold ?? 80,
        change.routerEnabled,
        undefined,
        change.routingMode,
        change.mutedParticipants,
        change.replyCleanup,
        undefined,
        undefined,
        undefined,
        change.worktreeEnabled,
        change.worktreeProjectId,
      );
      setConversationContext(context);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function updateDefaultResponder(channel: Channel, agentId: string) {
    setError(null);
    try {
      const context = await updateConversationSettings(
        channel.id,
        conversationContext?.auto_compact ?? false,
        conversationContext?.compact_threshold ?? 80,
        undefined,
        agentId,
      );
      setConversationContext(context);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  function openMenu(
    event: ReactMouseEvent,
    kind: "agent" | "channel" | "conversation",
    channel: Channel,
    agent: AgentProfile | null = null,
  ) {
    event.preventDefault();
    event.stopPropagation();
    setMenu({ kind, channel, agent, task: null, x: event.clientX, y: event.clientY });
  }

  function openMenuFromButton(
    event: ReactMouseEvent<HTMLButtonElement>,
    kind: "agent" | "channel" | "conversation",
    channel: Channel,
    agent: AgentProfile | null = null,
  ) {
    event.preventDefault();
    event.stopPropagation();
    const rect = event.currentTarget.getBoundingClientRect();
    setMenu({ kind, channel, agent, task: null, x: rect.right - 4, y: rect.bottom + 4 });
  }

  function openMenuFromKey(
    event: ReactKeyboardEvent<HTMLButtonElement>,
    kind: "agent" | "channel" | "conversation",
    channel: Channel,
    agent: AgentProfile | null = null,
  ) {
    if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
    event.preventDefault();
    const rect = event.currentTarget.getBoundingClientRect();
    setMenu({ kind, channel, agent, task: null, x: rect.left + 24, y: rect.bottom + 4 });
  }

  async function handleMarkSessionRead(channelId: string) {
    try {
      await markSessionRead(channelId);
      sessionStatusOverrides.current[channelId] = {
        ...sessionStatusOverrides.current[channelId],
        unread: false,
      };
      setSessionStatuses((current) => {
        const existing = current[channelId];
        if (!existing) return current;
        return { ...current, [channelId]: { ...existing, unread: false } };
      });
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function handleMarkSessionUnread(channelId: string) {
    try {
      await markSessionUnread(channelId);
      const muted = workspaceMuted || (sessionStatuses[channelId]?.muted ?? false);
      sessionStatusOverrides.current[channelId] = {
        ...sessionStatusOverrides.current[channelId],
        unread: !muted,
      };
      setSessionStatuses((current) => {
        const existing = current[channelId];
        if (!existing) return current;
        return {
          ...current,
          [channelId]: { ...existing, unread: !muted },
        };
      });
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function handleSetSessionMuted(channelId: string, muted: boolean) {
    try {
      await setSessionMuted(channelId, muted);
      sessionStatusOverrides.current[channelId] = {
        ...sessionStatusOverrides.current[channelId],
        muted,
        unread: muted ? false : sessionStatusOverrides.current[channelId]?.unread,
      };
      setSessionStatuses((current) => {
        const existing = current[channelId];
        if (!existing) return current;
        return {
          ...current,
          [channelId]: {
            ...existing,
            muted,
            unread: muted ? false : existing.unread,
          },
        };
      });
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function handleSetWorkspaceMuted(muted: boolean) {
    try {
      await setWorkspaceMuted(muted);
      setWorkspaceMutedState(muted);
      if (muted) {
        setSessionStatuses((current) => {
          const next: Record<string, SessionStatusView> = {};
          for (const [id, view] of Object.entries(current)) {
            next[id] = { ...view, muted: true, unread: false };
          }
          return next;
        });
      } else {
        await refreshSessionStatuses();
      }
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  function openBoard() {
    setView("board");
    void refreshSessionStatuses();
  }

  async function togglePin(channel: Channel) {
    setError(null);
    try {
      await setChannelPinned(channel.id, !channel.pinned);
      await refreshChannels();
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function handleToggleArchive(task: Task) {
    setError(null);
    setBusy("archive-task");
    try {
      const updated = task.archived
        ? await unarchiveTask(task.id)
        : await archiveTask(task.id);
      await refreshTasks(updated.id);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  function openModelMenu(event: ReactMouseEvent<HTMLButtonElement>) {
    const rect = event.currentTarget.getBoundingClientRect();
    openModelMenuAt(rect.left, rect.top);
  }

  /// Open the model menu anchored to the composer, for `/model` with no name.
  function openModelMenuAboveComposer() {
    const rect = composerRef.current?.getBoundingClientRect();
    if (!rect) return;
    openModelMenuAt(rect.left, rect.top);
  }

  function openModelMenuAt(left: number, top: number) {
    const scopeProvider =
      selectedChannel?.kind === "conversation" && conversationContext
        ? modelSettings?.providers.find(
            (provider) => provider.id === conversationContext.provider_id,
          )
        : modelSettings?.providers.find((provider) => provider.active);
    const followItem =
      selectedChannel?.kind === "conversation" &&
      conversationContext &&
      !conversationContext.model_follows_default
        ? 1
        : 0;
    const modelCount = (scopeProvider?.models.length ?? 1) + followItem;
    setModelMenu({
      x: left,
      y: Math.max(8, top - 12 - (modelCount + 1) * 34),
    });
  }

  /// Change the model that answers here: the conversation's own model in a
  /// conversation, the default everywhere else (ADR-0049).
  async function handleComposerModel(providerId: string, model: string) {
    setError(null);
    try {
      if (selectedChannel?.kind === "conversation" && conversationContext) {
        const context = await updateConversationSettings(
          selectedChannel.id,
          conversationContext.auto_compact,
          conversationContext.compact_threshold,
          undefined,
          undefined,
          undefined,
          undefined,
          undefined,
          providerId,
          model,
          false,
        );
        setConversationContext(context);
        return;
      }
      setModelSettings(await setActiveModel(providerId, model));
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  /// Drop a conversation's pinned model and follow the default again.
  async function handleFollowDefaultModel() {
    if (selectedChannel?.kind !== "conversation" || !conversationContext) return;
    setError(null);
    try {
      const context = await updateConversationSettings(
        selectedChannel.id,
        conversationContext.auto_compact,
        conversationContext.compact_threshold,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        true,
      );
      setConversationContext(context);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  function openRenameDialog(channel: Channel) {
    setDialog({ kind: "rename-channel", channel });
    setDialogName(channel.name);
    setDialogTopic(channel.topic);
    setDialogError(null);
  }

  function openDeleteDialog(channel: Channel) {
    setDialog({ kind: "delete-channel", channel });
    setDialogError(null);
  }

  function openClearDialog(channel: Channel, agent: AgentProfile) {
    setDialog({ kind: "clear-history", channel, agent });
    setDialogError(null);
  }

  function closeDialog() {
    if (!dialogBusy) setDialog(null);
  }

  async function submitRename(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!dialog || dialog.kind !== "rename-channel") return;
    const target = dialog.channel;
    setDialogBusy(true);
    setDialogError(null);
    try {
      await renameChannel(target.id, dialogName, dialogTopic);
      setDialog(null);
      await refreshChannels(target.id);
    } catch (err) {
      setDialogError(errorMessage(err));
    } finally {
      setDialogBusy(false);
    }
  }

  async function submitDelete() {
    if (!dialog || dialog.kind !== "delete-channel") return;
    const target = dialog.channel;
    setDialogBusy(true);
    setDialogError(null);
    try {
      await deleteChannel(target.id);
      setDialog(null);
      await refreshChannels();
    } catch (err) {
      setDialogError(errorMessage(err));
    } finally {
      setDialogBusy(false);
    }
  }

  async function submitClear() {
    if (!dialog || dialog.kind !== "clear-history") return;
    const target = dialog.channel;
    setDialogBusy(true);
    setDialogError(null);
    try {
      await clearChannelMessages(target.id);
      setDialog(null);
      await refreshChannels(target.id);
      await refreshMessages(target.id);
    } catch (err) {
      setDialogError(errorMessage(err));
    } finally {
      setDialogBusy(false);
    }
  }

  function openEditAgentDialog(agent: AgentProfile) {
    setDialog({ kind: "edit-agent", agent });
    setDialogName(agent.name);
    setDialogRole(agent.role);
    setDialogTools([...agent.tools]);
    setDialogAvatar(agent.avatar);
    setDialogError(null);
  }

  function toggleTool(name: string) {
    setDialogTools((current) =>
      current.includes(name)
        ? current.filter((tool) => tool !== name)
        : [...current, name],
    );
  }

  async function submitEditAgent(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!dialog || dialog.kind !== "edit-agent") return;
    const target = dialog.agent;
    setDialogBusy(true);
    setDialogError(null);
    try {
      await updateAgent(
        target.id,
        dialogName,
        dialogRole,
        dialogTools,
        dialogAvatar === target.avatar ? undefined : dialogAvatar,
      );
      setDialog(null);
      await refreshAgents();
      await refreshChannels();
    } catch (err) {
      setDialogError(errorMessage(err));
    } finally {
      setDialogBusy(false);
    }
  }

  function acceptCommand(command: CommandInfo) {
    setCommandHint(null);
    setCommandExpanded(false);
    setCommandDismissed(true);
    setCommandAsMessage(false);
    setCommandIndex(0);
    setArgumentIndex(0);
    setArgumentDismissed(false);
    const next = acceptedDraft(command);
    if (next) {
      setDraft(next);
      composerRef.current?.focus();
      return;
    }
    void runCommand(`/${command.name}`);
  }

  function acceptArgument(suggestion: ArgumentSuggestion) {
    if (!argumentDraft) return;
    setDraft(`${draft.slice(0, argumentDraft.start)}${suggestion.value}`);
    setArgumentDismissed(true);
    setArgumentIndex(0);
    composerRef.current?.focus();
  }

  /// Dispatch a complete command line through the pure command planner, then
  /// carry out the action. #186 owns the menu and the parser; this owns what
  /// each command does.
  async function runCommand(line: string) {
    const parsed = await parseCommand(line);
    switch (parsed.kind) {
      case "not_a_command":
        await sendMessage(line);
        return;
      case "unknown":
        // A slash token followed by more text is a path or prose, not a
        // mistyped command, so it is sent instead of blocked (ADR-0038).
        if (hasArgumentsAfterCommandToken(line)) {
          await sendMessage(line);
          return;
        }
        setCommandHint(
          t("app.commandHint.unknown"),
        );
        setCommandDismissed(true);
        return;
      case "missing_argument":
        setCommandHint(t("app.commandHint.usage", { usage: parsed.usage }));
        return;
      case "invocation": {
        const action = planCommand(parsed, commandTargets, runningTaskIds);
        // A notice keeps the draft so the user can correct an argument; a
        // command that did something clears it.
        if (action.kind === "notice" || action.kind === "error") {
          setNotice(null);
          setError(action.kind === "error" ? action.message : null);
          setCommandHint(action.message);
          setCommandDismissed(true);
          return;
        }
        setCommandHint(null);
        setCommandDismissed(false);
        setCommandExpanded(false);
        setCommandAsMessage(false);
        setArgumentIndex(0);
        setArgumentDismissed(false);
        setDraft("");
        await applyCommandAction(action);
        return;
      }
    }
  }

  async function applyCommandAction(action: Exclude<CommandAction, { kind: "notice" } | { kind: "error" }>) {
    switch (action.kind) {
      case "help":
        setCommandDismissed(false);
        setCommandExpanded(true);
        setCommandIndex(0);
        composerRef.current?.focus();
        return;

      case "open-new-conversation":
        openNewConversation();
        if (action.participants.length > 0) {
          setConversationIds(action.participants);
        }
        return;

      case "open-delete": {
        const channel = channels.find((candidate) => candidate.id === action.channelId);
        if (channel) openDeleteDialog(channel);
        return;
      }

      case "open-note":
        // The conversation note lives in the context popover; open it there
        // rather than duplicating the editor in the composer.
        setContextOpenSignal((value) => value + 1);
        return;

      case "open-settings":
        setSettingsSection(action.section);
        setView("settings");
        return;

      case "open-model-menu":
        openModelMenuAboveComposer();
        return;

      case "open-task":
        setTaskDescription(action.description);
        startTaskForCurrentChannel();
        return;

      case "set-approval": {
        if (
          action.mode === "trusted" &&
          !window.confirm(t("app.confirm.bypass"))
        ) {
          return;
        }
        setChannelApproval(action.mode);
        setNotice(
          t("app.notice.approvalModeSet", {
            mode: approvalLevelLabel(action.mode),
          }),
        );
        return;
      }

      case "compact": {
        const channel = channels.find((candidate) => candidate.id === action.channelId);
        if (channel) await compactChannel(channel, action.agentId ?? undefined);
        return;
      }

      case "clear": {
        const channel = channels.find((candidate) => candidate.id === action.channelId);
        if (channel) await clearContextForChannel(channel, action.agentId ?? undefined);
        return;
      }

      case "rename": {
        setError(null);
        try {
          await renameChannel(action.channelId, action.name, action.topic);
          await refreshChannels(action.channelId);
          setNotice(t("app.notice.renamed", { name: action.name }));
        } catch (err) {
          setError(errorMessage(err));
        }
        return;
      }

      case "pin": {
        setError(null);
        try {
          await setChannelPinned(action.channelId, action.pinned);
          await refreshChannels(action.channelId);
          setNotice(
            action.pinned ? t("app.notice.pinned") : t("app.notice.unpinned"),
          );
        } catch (err) {
          setError(errorMessage(err));
        }
        return;
      }

      case "stop": {
        if (
          !window.confirm(
            t(
              action.taskIds.length === 1
                ? "app.confirm.cancelTasksOne"
                : "app.confirm.cancelTasksOther",
              { count: action.taskIds.length },
            ),
          )
        ) {
          return;
        }
        setError(null);
        let cancelled = 0;
        for (const taskId of action.taskIds) {
          try {
            await cancelTask(taskId, "Cancelled from the composer");
            cancelled += 1;
          } catch (err) {
            setError(errorMessage(err));
          }
        }
        await refreshTasks(selectedChannel?.id ?? undefined);
        setNotice(
          cancelled > 0
            ? t(
                cancelled === 1
                  ? "app.notice.cancelledOne"
                  : "app.notice.cancelledOther",
                { count: cancelled },
              )
            : t("app.notice.noTasksCancelled"),
        );
        return;
      }

      case "remember": {
        setError(null);
        try {
          const saved = await addMemoryEntry(action.content, "note", {
            agentId: action.agentId ?? undefined,
            channelId: action.channelId ?? undefined,
          });
          const scope = action.channelId
            ? t("app.scope.thisConversation")
            : action.agentId
              ? t("app.scope.thisAgent")
              : t("app.scope.workspace");
          setContextVersion((version) => version + 1);
          setNotice(
            saved.redacted
              ? t("app.notice.savedWithRedaction", { scope })
              : t("app.notice.saved", { scope }),
          );
        } catch (err) {
          setError(errorMessage(err));
        }
        return;
      }

      case "side-question": {
        if (!selectedChannel) return;
        setSideQuestionBusy(true);
        setError(null);
        try {
          const answer = await askSideQuestion(selectedChannel.id, action.question, {
            agentId: action.agentId ?? selectedAgent?.id,
            approvalLevel: channelApproval,
          });
          setSideAnswer(answer);
          setNotice(null);
        } catch (err) {
          setError(errorMessage(err));
        } finally {
          setSideQuestionBusy(false);
        }
        return;
      }

      case "save-note": {
        setError(null);
        try {
          const saved = await saveMemoryNote(action.content, action.channelId);
          setContextVersion((version) => version + 1);
          setNotice(
            saved.redacted
              ? t("app.notice.noteSavedWithRedaction")
              : t("app.notice.noteSaved"),
          );
        } catch (err) {
          setError(errorMessage(err));
        }
        return;
      }
    }
  }

  async function sendCommandDraft() {
    const line = draft.trim();
    if (!line) return;
    setSending(true);
    setError(null);
    try {
      await runCommand(line);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setSending(false);
    }
  }

  /// Fold one turn lifecycle event into the streaming state (ADR-0041).
  function handleTurnEvent(turn: TurnEvent) {
    const id = turn.turn_id;
    if (turn.type === "turn_started") {
      const target = turn.target;
      const channelId = target.kind === "conversation" ? target.channel_id : null;
      const runId = target.kind === "task" ? target.run_id : null;
      const agentId = target.agent_id;
      if (channelId) {
        applySessionStatusEvent({ channel_id: channelId, status: "working" });
      }
      turnAgentsRef.current[id] = agentId;
      setStreamingTurns((current) => ({
        ...current,
        [id]: current[id] ?? {
          channelId,
          runId,
          agentId,
          text: "",
          reasoning: "",
          tools: [],
        },
      }));
      return;
    }
    if (turn.type === "text_delta" || turn.type === "reasoning_delta") {
      if (turn.type === "text_delta") {
        const agentId = turnAgentsRef.current[id];
        if (agentId && turn.text) {
          setStreamedAgents((current) =>
            current.includes(agentId) ? current : [...current, agentId],
          );
        }
      }
      setStreamingTurns((current) => {
        const existing = current[id];
        if (!existing) return current;
        return {
          ...current,
          [id]:
            turn.type === "text_delta"
              ? { ...existing, text: existing.text + turn.text }
              : { ...existing, reasoning: existing.reasoning + turn.text },
        };
      });
      return;
    }
    if (turn.type === "approval_required") {
      const channelId = streamingTurnsRef.current[id]?.channelId ?? null;
      if (channelId) {
        applySessionStatusEvent({ channel_id: channelId, status: "needs_you" });
      }
      return;
    }
    if (turn.type === "tool_call_started") {
      setStreamingTurns((current) => {
        const existing = current[id];
        if (!existing) return current;
        return {
          ...current,
          [id]: {
            ...existing,
            tools: [...existing.tools, { name: turn.call.name, running: true }],
          },
        };
      });
      return;
    }
    if (turn.type === "tool_call_finished") {
      setStreamingTurns((current) => {
        const existing = current[id];
        if (!existing) return current;
        const tools = [...existing.tools];
        for (let index = tools.length - 1; index >= 0; index -= 1) {
          if (tools[index].running) {
            tools[index] = { ...tools[index], running: false };
            break;
          }
        }
        return { ...current, [id]: { ...existing, tools } };
      });
      return;
    }
    if (turn.type === "turn_done" || turn.type === "turn_error") {
      // The terminal event follows persistence, so the stored message is
      // authoritative: refresh and drop the live bubble. Read from the live
      // ref, because `setStreamingTurns` has not re-rendered yet and this
      // callback's closure holds the map from its registration.
      //
      // A task turn is stored by the assignment service before its terminal
      // event, but a channel reply is posted by the scheduler afterwards, so
      // the refreshed timeline can briefly lag. `streamedAgents` keeps its
      // typing placeholder from reappearing in that gap.
      const finished = streamingTurnsRef.current[id];
      delete turnAgentsRef.current[id];
      setStreamingTurns((current) => {
        const next = { ...current };
        delete next[id];
        return next;
      });
      if (finished?.channelId) {
        setContextVersion((version) => version + 1);
        refreshMessages(finished.channelId).catch((err) => setError(errorMessage(err)));
        applySessionStatusEvent({
          channel_id: finished.channelId,
          status: turn.type === "turn_error" ? "blocked" : "done",
        });
      }
      // A task turn settles into the task list and, when open, its detail.
      if (finished?.runId) {
        refreshTasks().catch((err) => setError(errorMessage(err)));
        if (selectedTaskId) {
          refreshTaskDetail(selectedTaskId).catch((err) => setError(errorMessage(err)));
        }
      }
      if (turn.type === "turn_error" && turn.error) {
        // CowBot's own relay answers `402` until the account is topped up, and
        // every new account starts at $0.00 — so that is what a first chat
        // meets rather than an edge case (ADR-0079). Its own words name a
        // status code instead of the fix, so this points at the wallet. Only
        // CowBot's provider gets that wording: another vendor's `402` means
        // something else, and its message is left exactly as it arrived.
        const official =
          activeModelProvider?.official === true ||
          modelSettings?.providers.some(
            (provider) =>
              provider.official && provider.id === conversationScope?.provider_id,
          ) === true;
        setError(
          official && mayBeOutOfCredit(turn.error)
            ? t("models.official.credit.turnFailed")
            : turn.error,
        );
      }
    }
  }

  /// Stop one live turn by id (ADR-0041).
  ///
  /// `false` means the turn was already over — two people watching a channel,
  /// or a click that landed after the answer. That is not an error; the bubble
  /// closes on its own terminal event.
  async function stopTurn(turnId: string) {
    try {
      const stopped = await cancelTurn(turnId);
      if (!stopped) setNotice(t("app.chat.nothingToStop"));
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  /// Stop the one live turn answering in the selected channel.
  async function stopCurrentTurn() {
    const entries = Object.entries(streamingTurns);
    const match = entries.find(
      ([, turn]) => selectedId && turn.channelId === selectedId,
    );
    if (!match) return;
    await stopTurn(match[0]);
  }

  async function sendMessage(text: string = draft) {
    if (sending) return false;
    const content = text.trim();
    if (!content || !selectedChannel || conversationFull) return false;

    setSending(true);
    setError(null);
    try {
      const posted = await postMessage(selectedChannel.id, content, channelApproval);
      const conversationAgents =
        selectedChannel.kind === "conversation" && conversationContext
          ? conversationContext.participants
              .map((participant) =>
                agents.find((agent) => agent.id === participant.agent_id),
              )
              .filter((agent): agent is AgentProfile => agent !== undefined)
          : [];
      const recipients =
        conversationAgents.length > 0
          ? conversationAgents
          : selectedAgent
            ? [selectedAgent]
            : addressedAgents(posted.content, agents);
      setPendingReply(
        recipients.length > 0
          ? { channelId: selectedChannel.id, messageId: posted.id, agents: recipients }
          : null,
      );
      // A new message starts a new wait: nothing has streamed for it yet.
      setStreamedAgents([]);
      setDraft("");
      // The sent message is now in the branch, so a captured draft must not be
      // appended a second time by the context preview.
      setContextTarget((current) =>
        current && current.kind === "conversation" && current.draft
          ? { ...current, draft: undefined }
          : current,
      );
      setPreviews((current) => ({ ...current, [selectedChannel.id]: posted }));
      await refreshMessages(selectedChannel.id);
      return true;
    } catch (err) {
      setError(errorMessage(err));
      return false;
    } finally {
      setSending(false);
    }
  }

  function acceptMention(name: string) {
    setDraft((current) =>
      current.replace(
        /(^|\s)@[\p{L}\p{N}_-]*$/u,
        (_match, prefix: string) => `${prefix}@${name} `,
      ),
    );
    setMentionDismissed(true);
    setMentionIndex(0);
    composerRef.current?.focus();
  }

  function handleComposerKeyDown(event: ReactKeyboardEvent<HTMLTextAreaElement>) {
    if (argumentCandidates.length > 0) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setArgumentIndex(
          (current) => (current + 1) % argumentCandidates.length,
        );
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        setArgumentIndex(
          (current) =>
            (current - 1 + argumentCandidates.length) % argumentCandidates.length,
        );
        return;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        event.preventDefault();
        const candidate = argumentCandidates[activeArgumentIndex];
        if (candidate) acceptArgument(candidate);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setArgumentDismissed(true);
        return;
      }
    }
    if (commandCandidates.length > 0) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setCommandIndex((current) => (current + 1) % commandCandidates.length);
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        setCommandIndex(
          (current) =>
            (current - 1 + commandCandidates.length) % commandCandidates.length,
        );
        return;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        event.preventDefault();
        const candidate = commandCandidates[activeCommandIndex];
        if (candidate) acceptCommand(candidate);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setCommandDismissed(true);
        setCommandExpanded(false);
        setCommandHint(null);
        setCommandAsMessage(findDraftCommand(draft, commandCatalogue) === null);
        return;
      }
    }
    if (mentionCandidates.length > 0) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setMentionIndex((current) => (current + 1) % mentionCandidates.length);
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        setMentionIndex(
          (current) =>
            (current - 1 + mentionCandidates.length) % mentionCandidates.length,
        );
        return;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        event.preventDefault();
        const candidate = mentionCandidates[activeMentionIndex];
        if (candidate) acceptMention(candidate.name);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setMentionDismissed(true);
        return;
      }
    }
    if (event.key === "Escape" && isCommandDraft(draft)) {
      event.preventDefault();
      setCommandDismissed(true);
      setCommandExpanded(false);
      setCommandHint(null);
      // A mistyped command becomes a plain message on the next Enter; a real
      // command keeps its command path, so the draft is only downgraded when
      // the catalogue does not know it.
      setCommandAsMessage(findDraftCommand(draft, commandCatalogue) === null);
      return;
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      if (conversationFull) return;
      // Escape on an unknown command marks this draft as a message; every
      // other slash draft goes through the command path.
      if (
        commandCatalogue.length > 0 &&
        isCommandDraft(draft) &&
        !commandAsMessage
      ) {
        void sendCommandDraft();
        return;
      }
      void sendMessage();
    }
  }

  function openExternal(url: string) {
    openUrl(url).catch((err) => setError(errorMessage(err)));
  }

  function openNewChannel() {
    setView("chat");
    setCreatingChannel(true);
    setError(null);
  }

  function openChannel(channelId: string) {
    setSelectedId(channelId);
    setView("chat");
  }

  const openTeamSettings = () => setSettingsSection("team");
  function openTask(taskId: string) {
    setView("chat");
    setCreatingTask(false);
    setSelectedTaskId(taskId);
    setInspectorTab("task");
  }

  function toggleInspector(tab: InspectorTab) {
    setInspectorTab((current) => (current === tab ? null : tab));
  }

  function inspectConversationContext(agentId: string) {
    if (!selectedChannel) return;
    const participant = conversationParticipants.find(
      (candidate) => candidate.agent_id === agentId,
    );
    setContextTarget({
      kind: "conversation",
      channelId: selectedChannel.id,
      agentId,
      agentName: participant?.agent_name ?? "",
      title: selectedChannel.name,
      draft: draft.trim() ? draft.trim() : undefined,
      planMode: channelApproval === "plan_only",
    });
    setInspectorTab("context");
  }

  function inspectRunContext(runId: string) {
    setContextTarget({ kind: "run", runId });
    setInspectorTab("context");
  }

  function startCreatingTask() {
    setInspectorTab(null);
    setView("tasks");
    setCreatingTask(true);
    setError(null);
  }

  function startTaskForCurrentChannel() {
    if (!selectedChannel) return;
    setTaskChannel(selectedChannel.id);
    if (selectedAgent) setTaskAssignee(selectedAgent.id);
    startCreatingTask();
  }

  async function handleCreateTask(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const description = taskDescription.trim();
    const expectedOutput = taskOutput.trim();
    if (!description || !expectedOutput || !taskAssignee) return;

    setBusy("create-task");
    setError(null);
    try {
      const task = await createTask({
        description,
        expectedOutput,
        assignee: taskAssignee,
        channelId: taskChannel || null,
        approvalLevel: taskApproval,
        worktree:
          worktreeEnabled && taskProject && taskBaseBranch
            ? { projectId: taskProject, baseBranch: taskBaseBranch }
            : null,
      });
      setCreatingTask(false);
      setTaskDescription("");
      setTaskOutput("");
      setTaskChannel("");
      setWorktreeEnabled(false);
      setTaskProject("");
      setTaskBaseBranch("");
      setProjectBranches(null);
      await refreshTasks(task.id);
      setSelectedTaskId(task.id);
      setView("chat");
      setInspectorTab("task");
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function instantiateTemplate(templateId: string) {
    const added = await instantiateAgents(templateId);
    await refreshAgents();
    const nextChannels = await ensureAgentChannels();
    const preferred = added[0]
      ? nextChannels.find((channel) => channel.agent_id === added[0].id)?.id
      : undefined;
    applyChannels(nextChannels, preferred);
    if (added[0]) setTaskAssignee(added[0].id);
    return added;
  }

  async function handleAddAgents() {
    if (!templateId) return;
    setBusy("add-agents");
    setError(null);
    try {
      await instantiateTemplate(templateId);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function handleAddProject(path: string) {
    setBusy("add-project");
    setError(null);
    try {
      setProjects(await addProject(path));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function handleRemoveProject(project: Project) {
    setBusy("remove-project");
    setError(null);
    try {
      setProjects(await removeProject(project.id));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function handleUpdateProjectWorktreeConfig(
    project: Project,
    sharedDirs: string[],
    setup: string | null,
    archive: string | null,
  ) {
    setBusy("project-worktree-config");
    setError(null);
    try {
      setProjects(
        await updateProjectWorktreeConfig(project.id, sharedDirs, setup, archive),
      );
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function handleCompleteOnboarding() {
    const next = await completeOnboarding();
    setOnboarding(next);
  }

  async function handleCancelTask() {
    if (!selectedTaskId) return;
    if (!window.confirm(t("app.confirm.cancelTaskDetail"))) return;

    setBusy("cancel-task");
    setError(null);
    try {
      await cancelTask(selectedTaskId, "Cancelled in desktop");
      await refreshTasks();
      await refreshTaskDetail(selectedTaskId);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function handleDiscardWorktree() {
    if (!selectedTaskId) return;

    setBusy("discard-worktree");
    setError(null);
    try {
      await discardTaskWorktree(selectedTaskId);
      setNotice(t("app.notice.worktreeDiscarded"));
      await refreshTasks();
      await refreshTaskDetail(selectedTaskId);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  /// Quit from the account menu, after warning about work in progress.
  ///
  /// The tray's Quit refuses outright while something runs and says why; this
  /// entry is the deliberate way to end it anyway. The window's × only hides
  /// CowBot (ADR-0064).
  async function handleQuit() {
    const busy = runningTasks.size > 0 || pendingReply !== null;
    if ((busy || !(await quitApp())) && window.confirm(t("app.confirm.quitRunning"))) {
      await quitApp(true);
    }
  }

  async function handleRunTask(
    taskId: string,
    approvalLevel: ApprovalLevel = taskApproval,
  ) {    setError(null);
    setRunningTasks((current) => new Set(current).add(taskId));
    try {
      await runTask(taskId, approvalLevel);
      await refreshTasks();
    } catch (err) {
      setRunningTasks((current) => {
        const next = new Set(current);
        next.delete(taskId);
        return next;
      });
      setError(errorMessage(err));
    }
  }

  async function handleApprovePlan(taskId: string) {
    setBusy("approve-plan");
    setError(null);
    try {
      await approveTaskPlan(taskId);
      setTaskApproval("ask");
      setChannelApproval("ask");
      await handleRunTask(taskId, "ask");
      await refreshTasks();
      if (selectedTaskId) await refreshTaskDetail(selectedTaskId);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function handleAnswerQuestion(assignmentId: string, answer: string) {
    setAnsweringAssignment(assignmentId);
    setError(null);
    try {
      await answerQuestion(assignmentId, answer);
      await refreshTasks();
      if (selectedTaskId) await refreshTaskDetail(selectedTaskId);
      scheduleOverviewRefresh();
    } catch (err) {
      setError(errorMessage(err));
      throw err;
    } finally {
      setAnsweringAssignment(null);
    }
  }

  async function handleDecideApproval(
    approval: Approval,
    approved: boolean,
    forSession = false,
  ) {
    setBusy(approval.id);
    setError(null);
    try {
      await decideApproval(approval.id, approved, forSession);
      await refreshApprovals();
      await refreshTasks();
      if (selectedTaskId) await refreshTaskDetail(selectedTaskId);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  const composerTarget = selectedAgent
    ? selectedAgent.name
    : selectedChannel
      ? `#${selectedChannel.name}`
      : t("app.composer.targetTeam");

  function previewSnippet(message: ChannelMessage, channel: Channel): string {
    const text = plainTextPreview(message.content);
    const fromOwnAgent =
      channel.agent_id !== null &&
      message.sender.type === "Agent" &&
      message.sender.id === channel.agent_id;
    return fromOwnAgent
      ? text
      : `${senderLabel(message, session, agents)}: ${text}`;
  }

  function participantLabel(agentId: string): string {
    return (
      conversationParticipants.find(
        (participant) => participant.agent_id === agentId,
      )?.agent_name ?? agentName(agents, agentId)
    );
  }

  /**
   * Reload-safe Answered-by line and routing details for one user message.
   *
   * The persisted turn supplies history after a restart; the reply event adds
   * per-agent outcomes from this session.
   */
  function renderRouteLine(message: ChannelMessage) {
    if (conversationParticipants.length <= 1) return null;
    const turn = conversationTurns[message.id];
    const outcome = replyOutcomes[message.id];
    if (!turn && !outcome) return null;

    const source: RouteSource | null =
      turn?.source ?? ((outcome?.route as RouteSource | null) ?? null);
    const selected = outcome?.selected.length
      ? outcome.selected
      : turn?.selected_agents ?? [];
    const replied = outcome?.replied ?? [];
    const failed = outcome?.failed ?? [];
    const skipped = outcome?.skipped ?? [];
    const answered = replied.length > 0 ? replied : selected;
    const routeLabel =
      source === "mention"
        ? t("app.route.byMention")
        : source === "router"
          ? t("app.route.byRouting")
          : source === "rotation"
            ? t("app.route.byRotation")
            : source === "default"
              ? t("app.route.byDefault")
              : "";

    if (source === "silent") {
      return (
        <li className="chat-route-row">
          <span className="route-note">
            {t("app.route.nobody")}
          </span>
        </li>
      );
    }
    if (source === "unmatched") {
      const unknown = turn?.unknown_mentions ?? [];
      return (
        <li className="chat-route-row">
          <span className="route-note route-note-warning">
            {t("app.route.unmatched", {
              names:
                unknown.length > 0
                  ? unknown.map((name) => `@${name}`).join(", ")
                  : t("app.route.theMention"),
            })}
          </span>
        </li>
      );
    }
    if (answered.length === 0 && failed.length === 0 && skipped.length === 0) {
      return null;
    }

    return (
      <li className="chat-route-row">
        <span className="route-answered">
          {answered.length > 0
            ? t("app.route.answered", {
                route: routeLabel,
                names: answered.map(participantLabel).join(", "),
              })
            : t("app.route.noReply")}
        </span>
        {failed.length > 0 ? (
          <span className="route-chip route-chip-failed">
            {t("app.route.failed", {
              names: failed.map(participantLabel).join(", "),
            })}
          </span>
        ) : null}
        {skipped.length > 0 ? (
          <span className="route-chip">
            {t("app.route.skipped", {
              names: skipped.map(participantLabel).join(", "),
            })}
          </span>
        ) : null}
        {turn ? (
          <details className="route-details">
            <summary>{t("app.route.routing")}</summary>
            <div className="route-details-body">
              <p>
                <span>{t("app.route.source")}</span>
                {source ? routeSourceLabel(source) : t("app.route.unknown")}
              </p>
              {turn.selected_agents.length > 0 ? (
                <p>
                  <span>{t("app.route.selected")}</span>
                  {turn.selected_agents.map(participantLabel).join(", ")}
                </p>
              ) : null}
              {turn.unknown_mentions.length > 0 ? (
                <p>
                  <span>{t("app.route.notMatched")}</span>
                  {turn.unknown_mentions.map((name) => `@${name}`).join(", ")}
                </p>
              ) : null}
              {turn.reason ? (
                <p>
                  <span>{t("app.route.reason")}</span>
                  {turn.reason}
                </p>
              ) : null}
              {outcome ? (
                <p>
                  <span>{t("app.route.outcome")}</span>
                  {t("app.route.outcomeCounts", {
                    replied: replied.length,
                    failed: failed.length,
                    skipped: skipped.length,
                  })}
                </p>
              ) : null}
            </div>
          </details>
        ) : null}
      </li>
    );
  }

  const renderedMessages = useMemo(() => {
    let lastDay = "";
    return messages.map((message) => {
      const day = dayKey(message.created_at);
      const separator = day !== lastDay ? day : null;
      lastDay = day;
      return { message, separator };
    });
  }, [messages]);

  const menuItems: ContextMenuItem[] = (() => {
    if (!menu) return [];

    const channel = menu.channel;
    const menuAgent = menu.agent;
    const view = sessionStatuses[channel.id] ?? null;
    const sessionItems: ContextMenuItem[] = [
      {
        label: view?.unread
          ? t("app.menu.markRead")
          : t("app.menu.markUnread"),
        onSelect: () => {
          if (view?.unread) {
            void handleMarkSessionRead(channel.id);
          } else {
            void handleMarkSessionUnread(channel.id);
          }
        },
      },
      {
        label: view?.muted
          ? t("app.menu.unmute")
          : t("app.menu.mute"),
        onSelect: () => void handleSetSessionMuted(channel.id, !(view?.muted ?? false)),
      },
    ];
    return menu.kind === "agent"
      ? [
          ...(menuAgent
            ? [
                {
                  label: t("app.menu.editAgent"),
                  onSelect: () => openEditAgentDialog(menuAgent),
                },
              ]
            : []),
          {
            label: channel.pinned ? t("app.menu.unpin") : t("app.menu.pin"),
            onSelect: () => void togglePin(channel),
          },
          ...sessionItems,
          ...(menuAgent
            ? [
                {
                  label: t("app.menu.clearHistory"),
                  danger: true,
                  onSelect: () => openClearDialog(channel, menuAgent),
                },
              ]
            : []),
        ]
      : menu.kind === "conversation"
        ? [
            {
              label: t("app.menu.renameConversation"),
              onSelect: () => openRenameDialog(channel),
            },
            {
              label: channel.pinned ? t("app.menu.unpin") : t("app.menu.pin"),
              onSelect: () => void togglePin(channel),
            },
            {
              label: t("app.menu.compactContext"),
              onSelect: () => void compactChannel(channel),
            },
            {
              label: t("app.menu.clearContext"),
              onSelect: () => void clearContextForChannel(channel),
            },
            ...sessionItems,
            {
              label: t("app.menu.deleteConversation"),
              danger: true,
              onSelect: () => openDeleteDialog(channel),
            },
          ]
        : [
            {
              label: t("app.menu.renameChannel"),
              onSelect: () => openRenameDialog(channel),
            },
            {
              label: channel.pinned ? t("app.menu.unpin") : t("app.menu.pin"),
              onSelect: () => void togglePin(channel),
            },
            ...sessionItems,
            {
              label: t("app.menu.deleteChannel"),
              danger: true,
              onSelect: () => openDeleteDialog(channel),
            },
          ];
  })();

  const activeModelProvider =
    modelSettings?.providers.find((provider) => provider.active) ?? null;
  /// Whether the open conversation is answered by the offline echo model: no
  /// connection supplies it. A conversation reports `provider_id: null` when no
  /// connection is active, and a pinned conversation whose provider was deleted
  /// falls back to the default, so this matches what the turn will actually use
  /// (ADR-0012, ADR-0049). The echo model repeats the prompt, which reads as a
  /// bad answer rather than as missing configuration.
  const answersOnEchoModel = conversationContext
    ? conversationContext.provider_id === null
    : activeModelProvider === null;
  const offlineNoticeKey = selectedChannel?.id ?? null;
  const showOfflineModelNotice =
    answersOnEchoModel &&
    offlineNoticeKey !== null &&
    !offlineNoticeDismissed.has(offlineNoticeKey);
  /// A conversation runs on its own recorded model; channels and direct chats
  /// run on the default (ADR-0049).
  const conversationScope =
    selectedChannel?.kind === "conversation" ? conversationContext : null;
  const composerProvider = conversationScope
    ? (modelSettings?.providers.find(
        (provider) => provider.id === conversationScope.provider_id,
      ) ?? null)
    : activeModelProvider;
  const composerModel = conversationScope
    ? conversationScope.model
    : (activeModelProvider?.model ?? null);
  /// The offline runtime reports its placeholder model name; present it as
  /// "Offline model" when no connection supplies the conversation.
  const composerModelLabel = conversationScope
    ? conversationScope.provider_id
      ? conversationScope.model
      : t("app.model.offline")
    : (activeModelProvider?.model ?? t("app.model.offline"));
  const composerModelTitle = conversationScope
    ? t("app.model.conversationTitle", {
        model: composerModelLabel,
        scope: conversationScope.model_follows_default
          ? t("app.model.followsDefault")
          : t("app.model.pinned"),
      })
    : activeModelProvider
      ? t("app.model.providerTitle", {
          provider: activeModelProvider.name,
          model: activeModelProvider.model,
        })
      : t("app.model.offline");
  const modelMenuItems: ContextMenuItem[] = modelMenu
    ? [
        ...(composerProvider
          ? composerProvider.models.map((model) => ({
              label: `${model === composerModel ? "✓ " : ""}${model}`,
              onSelect: () =>
                void handleComposerModel(composerProvider.id, model),
            }))
          : [
              {
                label: t("app.model.offline"),
                onSelect: () => undefined,
              },
            ]),
        ...(conversationScope && !conversationScope.model_follows_default
          ? [
              {
                label: t("app.model.followDefault"),
                onSelect: () => void handleFollowDefaultModel(),
              },
            ]
          : []),
        {
          label: t("app.model.manage"),
          onSelect: () => {
            setModelMenu(null);
            setSettingsSection("model");
            setView("settings");
          },
        },
      ]
    : [];

  const taskInspectorPanel = selectedTask ? (
    <TaskDetail
      task={selectedTask}
      assignments={taskAssignments}
      runs={taskRuns}
      runTasks={taskRunTasks}
      worktree={taskWorktree}
      discardingWorktree={busy === "discard-worktree"}
      onDiscardWorktree={() => void handleDiscardWorktree()}
      onOpenTask={openTask}
      onInspectRun={inspectRunContext}
      cancelling={busy === "cancel-task"}
      onCancel={handleCancelTask}
      running={runningTasks.has(selectedTask.id)}
      onRun={() => handleRunTask(selectedTask.id)}
      onApprovePlan={() => void handleApprovePlan(selectedTask.id)}
      approvingPlan={busy === "approve-plan"}
      onAnswerQuestion={handleAnswerQuestion}
      answeringAssignment={answeringAssignment}
      onToggleArchive={() => void handleToggleArchive(selectedTask)}
      archiveBusy={busy === "archive-task"}
      onWorktreeChanged={() => {
        if (selectedTaskId) {
          void refreshTaskDetail(selectedTaskId).catch((err) =>
            setError(errorMessage(err)),
          );
        }
        void refreshOverview();
      }}
      localRuntime={localRuntime}
      onBack={() => setSelectedTaskId(null)}
    />
  ) : (
    <TaskList
      tasks={tasks}
      agents={agents}
      onOpenTask={openTask}
      onNewTask={startCreatingTask}
    />
  );

  const contextInspectorPanel = (
    <ContextInspector target={contextTarget} version={contextVersion} />
  );

  const titlebarActions = (
    <>
      <button
        type="button"
        className={`inspector-trigger${view === "board" ? " is-active" : ""}`}
        title={t("sessionStatus.boardOpen")}
        aria-label={t("sessionStatus.boardOpen")}
        aria-pressed={view === "board"}
        onClick={openBoard}
      >
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.7"
          aria-hidden="true"
        >
          <rect x="3" y="4" width="7" height="16" rx="1.5" />
          <rect x="14" y="4" width="7" height="10" rx="1.5" />
        </svg>
        {unreadSessionCount > 0 ? (
          <span className="inspector-trigger-count">{unreadSessionCount}</span>
        ) : null}
      </button>
      <button
        type="button"
        className={`inspector-trigger${inspectorTab === "approvals" ? " is-active" : ""}`}
        title={t("app.inspector.approvals")}
        aria-label={t("app.inspector.approvalsPending", {
          count: approvals.length,
        })}
        aria-pressed={inspectorTab === "approvals"}
        onClick={() => toggleInspector("approvals")}
      >
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.7"
          aria-hidden="true"
        >
          <path d="M9 11l3 3L22 4" />
          <path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11" />
        </svg>
        {approvals.length > 0 ? (
          <span className="inspector-trigger-count">{approvals.length}</span>
        ) : null}
      </button>
      <button
        type="button"
        className={`inspector-trigger${inspectorTab === "background" ? " is-active" : ""}`}
        title={t("app.inspector.background")}
        aria-label={t("app.inspector.backgroundActive", {
          count: activeOverviewCount,
        })}
        aria-pressed={inspectorTab === "background"}
        onClick={() => toggleInspector("background")}
      >
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.7"
          aria-hidden="true"
        >
          <path d="M3 12h4l3-8 4 16 3-8h4" />
        </svg>
        {activeOverviewCount > 0 ? (
          <span className="inspector-trigger-count">{activeOverviewCount}</span>
        ) : null}
      </button>
    </>
  );

  return (
    <div className={`app-shell${inspectorTab ? " with-inspector" : ""}`}>
      <TitleBar
        title={selectedChannel ? selectedChannelLabel : undefined}
        actions={titlebarActions}
        leading={<Wordmark />}
      />
      <div className={`app${inspectorTab ? " with-inspector" : ""}`}>
      <AppSidebar shell={{ activeOverviewByChannel, agents, availableProjects, busy, channelName, channelNameRef, channelTopic, chatRows, conversationDefaultResponder, conversationIds, conversationRouter, conversationRows, conversationSummaries, conversationTitle, conversationWorktreeProject, creatingChannel, creatingConversation, handleCreateChannel, handleCreateConversation, handleQuit, localRuntime, moveConversationParticipant, normalizedQuery, onboardingOpen, openBoard, openChannel, openExternal, openMenu, openMenuFromButton, openMenuFromKey, openNewChannel, openNewConversation, openTask, overviewNow, pendingReply, previewSnippet, previews, profileMenuOpen, query, runningTasks, selectedId, session, sessionStatuses, setChannelName, setChannelTopic, setConversationDefaultResponder, setConversationRouter, setConversationTitle, setConversationWorktreeProject, setConversationsOpen, setCreatingChannel, setCreatingConversation, setLanguageOpen, setProfileMenuOpen, setProfileOpen, setQuery, setSettingsSection, setSwitcherOpen, setView, settingsSection, showConversations, t, toggleConversationParticipant, unreadSessionCount, updater, view, visibleChats, visibleConversations }} />

      <main className="main" inert={onboardingOpen}>
        {error ? (
          <div className="error-banner" role="alert">
            <span>{error}</span>
            <button type="button" className="text-button" onClick={() => setError(null)}>
              {t("app.shell.dismiss")}
            </button>
          </div>
        ) : null}

        {notice ? (
          <div className="notice-banner" role="status">
            <span>{notice}</span>
            <button type="button" className="text-button" onClick={() => setNotice(null)}>
              {t("app.shell.dismiss")}
            </button>
          </div>
        ) : null}

        {loadError !== null && !loading ? (
          <div className="loading-state" role="alert">
            <p>{t("app.shell.loadFailed")}</p>
            <p className="settings-status is-error">{loadError}</p>
            <button
              type="button"
              className="primary-button"
              onClick={() => setLoadAttempt((attempt) => attempt + 1)}
            >
              {t("app.shell.retry")}
            </button>
          </div>
        ) : loading ? (
          <div className="loading-state">
            <p>{t("app.shell.opening")}</p>
          </div>
        ) : view === "chat" ? (
          <AppChatView shell={{ acceptArgument, acceptCommand, acceptMention, activeArgumentIndex, activeCommandIndex, activeMentionIndex, agents, approvalDetails, argumentCandidates, availableProjects, busy, channelApproval, channelIsStreaming, channelMentionNames, channelStreams, clearContextForChannel, commandAsMessage, commandCandidates, commandCatalogue, commandHint, compactChannel, composerModelLabel, composerModelTitle, composerRef, composerTarget, contextBusy, contextOpenSignal, conversationContext, conversationFull, conversationParticipantAvatars, conversationParticipantNames, conversationParticipants, conversationScope, defaultResponderName, draft, endRef, handleComposerKeyDown, handleDecideApproval, inlineApprovalTool, inlineApprovals, inspectConversationContext, localRuntime, mentionCandidates, messages, modelMenu, namingAgent, offlineNoticeKey, openModelMenu, openNewChannel, openNewConversation, projects, refreshAgents, refreshChannels, renderRouteLine, renderedMessages, selectedAgent, selectedChannel, selectedId, sendCommandDraft, sendMessage, sending, session, sessionStatuses, setArgumentDismissed, setArgumentIndex, setChannelApproval, setCommandAsMessage, setCommandDismissed, setCommandExpanded, setCommandHint, setCommandIndex, setContextVersion, setDraft, setOfflineNoticeDismissed, setRememberMessage, setSettingsSection, setSideAnswer, setView, showOfflineModelNotice, sideAnswer, sideQuestionBusy, startTaskForCurrentChannel, stopCurrentTurn, stopTurn, t, taskStream, tasks, threadRef, toolCallDetails, updateConversationOptions, updateConversationRouting, updateConversationSetting, updateDefaultResponder, waitingAgents, worktreeEnabled }} />
        ) : view === "board" ? (
          <SessionBoard
            rows={boardRows}
            now={sessionStatusNow}
            onOpenChannel={(channelId) => {
              openChannel(channelId);
            }}
            onRefresh={() => void refreshSessionStatuses()}
            onMarkRead={(channelId) => void handleMarkSessionRead(channelId)}
            onMarkUnread={(channelId) => void handleMarkSessionUnread(channelId)}
          />
        ) : view === "tasks" ? (
          <AppTasksView shell={{ agents, availableProjects, busy, channels, creatingTask, handleAddAgents, handleCreateTask, localRuntime, projectBranches, projectBranchesBusy, setCreatingTask, setTaskApproval, setTaskAssignee, setTaskBaseBranch, setTaskChannel, setTaskDescription, setTaskOutput, setTaskProject, setTemplateId, setView, setWorktreeEnabled, startCreatingTask, t, taskApproval, taskAssignee, taskBaseBranch, taskChannel, taskDescription, taskDescriptionRef, taskOutput, taskProject, templateId, templates, view, worktreeEnabled }} />
        ) : (
          <SettingsView
            session={session}
            agents={agents}
            templates={templates}
            templateId={templateId}
            busy={busy}
            updater={updater}
            tasksRunning={runningTasks.size > 0 || pendingReply !== null}
            section={settingsSection}
            projects={projects}
            localRuntime={localRuntime}
            workspaceMuted={workspaceMuted}
            onWorkspaceMutedChange={(muted) => void handleSetWorkspaceMuted(muted)}
            onSelectTemplate={setTemplateId}
            onAddAgents={handleAddAgents}
            onEditAgent={openEditAgentDialog}
            onSessionChange={setSession}
            onAddProject={handleAddProject}
            onRemoveProject={handleRemoveProject}
            onUpdateProjectWorktreeConfig={handleUpdateProjectWorktreeConfig}
            onExternalBotImported={() => {
              refreshAgents().catch((err) => setError(errorMessage(err)));
              refreshChannels().catch((err) => setError(errorMessage(err)));
              refreshTasks().catch((err) => setError(errorMessage(err)));
            }}
            onOpenLanguage={() => setLanguageOpen(true)}
            onOpenTask={openTask}
            onOpenTeam={openTeamSettings}
          />
        )}
      </main>

      <AppOverlays shell={{ agents, approvalDetails, approvals, availableTools, busy, closeDialog, contextInspectorPanel, dialog, dialogAvatar, dialogBusy, dialogError, dialogName, dialogRole, dialogTools, dialogTopic, handleCompleteOnboarding, handleDecideApproval, inspectorTab, instantiateTemplate, languageOpen, localRuntime, menu, menuItems, modelMenu, modelMenuItems, onboarding, onboardingOpen, openTask, overview, overviewNow, pendingReply, profileOpen, rememberMessage, runningTasks, selectedChannel, selectedChannelLabel, selectedId, session, sessionStatuses, setContextVersion, setDialogAvatar, setDialogName, setDialogRole, setDialogTopic, setInspectorTab, setLanguageOpen, setMenu, setModelMenu, setNotice, setProfileOpen, setRememberMessage, setSession, setSettingsSection, setSwitcherOpen, setView, submitClear, submitDelete, submitEditAgent, submitRename, switcherOpen, t, taskInspectorPanel, tasks, templates, toggleTool, toolCallDetails, view }} />
      </div>
    </div>
  );
}
