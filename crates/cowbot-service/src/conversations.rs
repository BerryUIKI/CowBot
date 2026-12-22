use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use cowbot_bus::EventBus;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::assignment::{AssignmentOrigin, AssignmentRequester};
use cowbot_core::channel::{Channel, ChannelId, ChannelMessage, Sender};
use cowbot_core::conversation::{
    compaction_sequences_are_valid, compaction_split_by, context_entry_tokens, context_usage_state,
    next_rotation, project_context, CacheUsageSummary, CompactionOutcome, CompactionWrite,
    ContextEntry, ContextEntryKind, ContextEvent, ContextEventKind, ContextProjection, ContextRole,
    ConversationContext, ConversationMode, ConversationParticipantContext, ConversationSettings,
    ConversationSettingsUpdate, ConversationTurn, RouteSource, RoutingMode, TurnId,
    CONTEXT_SUMMARY_INPUT_TOKENS, MAX_GROUP_PARTICIPANTS, MAX_ROUTED_AGENTS,
    MIN_GROUP_PARTICIPANTS,
};
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::event::{Event, EventPayload};
use cowbot_core::identity::WorkspaceId;
use cowbot_core::mention::resolve_mentions;
use cowbot_core::prompt::{PromptMemory, PromptSlot, PromptSlotName};
use cowbot_core::task::{AskerAttribution, Task, TaskId, TaskSource};
use cowbot_core::usage::{LlmCallKind, LlmCallRecord, TokenCounter, UsageTotals};
use cowbot_llm::{
    token_counter_for_model, ChatCompletionRequest, ChatCompletionResponse, ChatMessage, ChatRole,
    LlmProvider,
};
use cowbot_store::Store;
use cowbot_tools::ToolRegistry;

use crate::channel_agents::{
    ChannelAgentService, ChannelTurnOptions, ChannelTurnReport, ParticipantCapacity, Room,
};
use crate::channels::{normalize_channel_name, ChannelService};
use crate::compaction_locks::CompactionLocks;
use crate::memory::{MemoryService, RecalledMemory};
use crate::prompt_snapshots::{seal_with_context, PromptSnapshotService, SnapshotContext};
use crate::scheduler::{AssignmentScheduler, ConversationTurnRequest, CrewRunOptions};
use crate::session_decisions::SessionDecisions;
use crate::turns::TurnRunner;
use crate::worktrees::{worktree_checkout_note, WorktreeService};
use cowbot_core::turn::TurnControl;
use cowbot_core::worktree::{TaskWorktree, WorktreeStatus};

use crate::channel_agents::WhereFrom;

/// Longest conversation title accepted before a uniqueness suffix is added.
const MAX_TITLE_CHARS: usize = 68;

/// Time one router completion may take before the turn falls back.
const ROUTER_TIMEOUT: Duration = Duration::from_secs(20);

/// Time one compaction summary request may take. The per-branch lock is held
/// for this long at most, so a hung provider cannot block the branch until
/// the process restarts.
const COMPACTION_TIMEOUT: Duration = Duration::from_secs(120);

/// Display messages shown to the router.
const ROUTER_HISTORY_LIMIT: usize = 10;

/// Token budget for the router's rendered history.
const ROUTER_INPUT_TOKENS: u32 = 4_000;

/// Characters kept from one history message before rendering.
const ROUTER_MESSAGE_CHARS: usize = 800;

/// The router asks for one JSON object naming at most three participants.
const ROUTER_SYSTEM_PROMPT: &str = "You route messages in a group conversation. Given the \
participant roster, recent messages, and the latest user message, choose the participants who \
should answer. Reply with one JSON object only, for example {\"agents\": [\"Planner\"], \
\"reason\": \"why they should answer\"}. Name at most three participants exactly as they appear \
in the roster, or return an empty list when nobody should answer. Do not add any other text.";

/// One router decision attempt.
struct RouterDecision {
    agents: Vec<AgentProfile>,
    reason: Option<String>,
    /// Id shared by the turn row and the persisted router usage record.
    call_id: String,
    /// Why the router produced no usable selection, if it did.
    failure: Option<String>,
}

/// Application service for user-created conversation sessions (ADR-0030).
///
/// A single-agent conversation has one participant, a fixed model, and an
/// append-only context branch per participant. Display messages stay in
/// `messages`; the model request is assembled from `context_entries`.
#[derive(Clone)]
pub struct ConversationService {
    store: Store,
    bus: EventBus,
    workspace_id: WorkspaceId,
    channels: ChannelService,
    memory: MemoryService,
    session_decisions: Option<Arc<SessionDecisions>>,
    compaction_locks: Arc<CompactionLocks>,
    /// Shared turn registry for every turn this service spawns (ADR-0041).
    turns: Arc<TurnRunner>,
    /// Local worktree engine for conversation sessions (ADR-0092).
    worktrees: WorktreeService,
}

/// The conversation and roster one reply works against.
///
/// Loaded once by `ConversationService::reply`, so neither reply path re-reads
/// the roster.
struct ReplyContext<'a> {
    channel: &'a Channel,
    settings: &'a ConversationSettings,
    participants: &'a [AgentProfile],
    /// Who asked through an IM connector, when that was not the workspace
    /// owner (ADR-0091).
    asked_by: Option<AskerAttribution>,
}

impl ConversationService {
    pub fn new(store: Store, bus: EventBus, workspace_id: WorkspaceId) -> Self {
        let turns = Arc::new(TurnRunner::new(store.clone(), bus.clone()));
        let worktrees = WorktreeService::new(store.clone(), bus.clone());
        Self {
            channels: ChannelService::new(store.clone(), bus.clone()),
            memory: MemoryService::new(store.clone(), workspace_id.clone()),
            turns,
            worktrees,
            store,
            bus,
            workspace_id,
            session_decisions: None,
            compaction_locks: Arc::new(CompactionLocks::new()),
        }
    }

    /// Share the process-wide compaction registry with another service
    /// instance. The desktop and the channel agent service both handle
    /// conversation turns, so they must contend on the same per-branch locks.
    pub fn with_compaction_locks(mut self, locks: Arc<CompactionLocks>) -> Self {
        self.compaction_locks = locks;
        self
    }

    pub fn with_session_decisions(mut self, decisions: Option<Arc<SessionDecisions>>) -> Self {
        self.session_decisions = decisions;
        self
    }

    /// Share another service's turn registry.
    pub fn with_turns(mut self, turns: Arc<TurnRunner>) -> Self {
        self.turns = turns;
        self
    }

    /// Share the device's worktree service, with its project and environment
    /// resolvers (ADR-0092).
    pub fn with_worktrees(mut self, worktrees: WorktreeService) -> Self {
        self.worktrees = worktrees;
        self
    }

    /// Stop a running turn of this conversation service.
    pub fn cancel_turn(&self, turn: &TurnId) -> bool {
        self.turns.cancel(turn)
    }

    /// Create a single-agent conversation with a fixed provider and model.
    pub async fn create(
        &self,
        title: Option<&str>,
        agent_id: &AgentId,
        provider_id: Option<String>,
        model: &str,
    ) -> CowResult<Channel> {
        self.create_with(
            title,
            std::slice::from_ref(agent_id),
            provider_id,
            model,
            None,
            None,
        )
        .await
    }

    /// Create a group conversation with an ordered participant list.
    ///
    /// The participant order is selection order and is preserved for routing,
    /// display, and the default responder. Membership is fixed after creation.
    pub async fn create_group(
        &self,
        title: Option<&str>,
        agent_ids: &[AgentId],
        provider_id: Option<String>,
        model: &str,
        default_responder: Option<AgentId>,
    ) -> CowResult<Channel> {
        if !(MIN_GROUP_PARTICIPANTS..=MAX_GROUP_PARTICIPANTS).contains(&agent_ids.len()) {
            return Err(CowError::Config(format!(
                "a group conversation needs between {MIN_GROUP_PARTICIPANTS} and \
                 {MAX_GROUP_PARTICIPANTS} participants"
            )));
        }
        self.create_with(
            title,
            agent_ids,
            provider_id,
            model,
            default_responder,
            None,
        )
        .await
    }

    /// Create a group conversation whose turns run in a project's worktree.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_group_in_worktree(
        &self,
        title: Option<&str>,
        agent_ids: &[AgentId],
        provider_id: Option<String>,
        model: &str,
        default_responder: Option<AgentId>,
        worktree_project_id: Option<&str>,
    ) -> CowResult<Channel> {
        if !(MIN_GROUP_PARTICIPANTS..=MAX_GROUP_PARTICIPANTS).contains(&agent_ids.len()) {
            return Err(CowError::Config(format!(
                "a group conversation needs between {MIN_GROUP_PARTICIPANTS} and \
                 {MAX_GROUP_PARTICIPANTS} participants"
            )));
        }
        self.create_with(
            title,
            agent_ids,
            provider_id,
            model,
            default_responder,
            worktree_project_id,
        )
        .await
    }

    async fn create_with(
        &self,
        title: Option<&str>,
        agent_ids: &[AgentId],
        provider_id: Option<String>,
        model: &str,
        default_responder: Option<AgentId>,
        worktree_project_id: Option<&str>,
    ) -> CowResult<Channel> {
        if agent_ids.is_empty() {
            return Err(CowError::Config(
                "a conversation needs at least one participant".into(),
            ));
        }
        let unique: std::collections::HashSet<&AgentId> = agent_ids.iter().collect();
        if unique.len() != agent_ids.len() {
            return Err(CowError::Config(
                "a participant may appear only once in a conversation".into(),
            ));
        }

        let mut agents = Vec::with_capacity(agent_ids.len());
        for agent_id in agent_ids {
            let agent =
                self.store.get_agent(agent_id).await?.ok_or_else(|| {
                    CowError::Config(format!("agent '{}' was not found", agent_id.0))
                })?;
            agents.push(agent);
        }

        if let Some(responder) = &default_responder {
            if !agent_ids.contains(responder) {
                return Err(CowError::Config(
                    "the default responder must be a participant".into(),
                ));
            }
        }

        let model = model.trim();
        if model.is_empty() {
            return Err(CowError::Config(
                "a conversation needs a model; configure a model provider first".into(),
            ));
        }

        let names = agents
            .iter()
            .map(|agent| agent.name.clone())
            .collect::<Vec<_>>();
        let fallback_title = match names.as_slice() {
            [agent] => format!("Conversation with {agent}"),
            _ => names.join(", "),
        };
        let base = title
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or(&fallback_title);
        let base = truncate_title(&normalize_channel_name(base)?);
        let name = self.unique_name(&base).await?;

        let topic = match names.as_slice() {
            [agent] => format!("Conversation with {agent}"),
            _ => format!("Group conversation with {}", names.join(", ")),
        };
        let channel = Channel::conversation(name, topic);
        let settings = if agents.len() >= MIN_GROUP_PARTICIPANTS {
            ConversationSettings::group(
                channel.id.clone(),
                provider_id,
                model.to_string(),
                default_responder,
            )
        } else {
            ConversationSettings::new(channel.id.clone(), provider_id, model.to_string())
        };
        let mut settings = settings;
        let worktree_project_id = worktree_project_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToString::to_string);
        if let Some(project_id) = &worktree_project_id {
            settings.worktree_project_id = Some(project_id.clone());
            settings.worktree_enabled = true;
        }
        self.store
            .create_conversation(&self.workspace_id, &channel, &settings, agent_ids)
            .await?;
        self.bus
            .publish(Event::new(EventPayload::ChannelCreated(channel.clone())));
        Ok(channel)
    }

    pub async fn settings(&self, channel_id: &ChannelId) -> CowResult<ConversationSettings> {
        self.store
            .get_conversation_settings(channel_id)
            .await?
            .ok_or_else(|| {
                CowError::Config(format!("conversation '{}' has no settings", channel_id.0))
            })
    }

    pub async fn update_settings(
        &self,
        channel_id: &ChannelId,
        update: &ConversationSettingsUpdate,
    ) -> CowResult<ConversationSettings> {
        let mut settings = self.settings(channel_id).await?;
        if let Some(auto_compact) = update.auto_compact {
            settings.auto_compact = auto_compact;
        }
        if let Some(threshold) = update.compact_threshold {
            if !(1..=100).contains(&threshold) {
                return Err(CowError::Config(
                    "the compaction threshold must be between 1 and 100".into(),
                ));
            }
            settings.compact_threshold = threshold;
        }
        if let Some(router_enabled) = update.router_enabled {
            settings.router_enabled = router_enabled;
        }
        if let Some(responder) = &update.default_responder {
            let participants = self.store.list_channel_participants(channel_id).await?;
            if !participants
                .iter()
                .any(|participant| &participant.agent_id == responder)
            {
                return Err(CowError::Config(
                    "the default responder must be a participant".into(),
                ));
            }
            settings.default_responder = Some(responder.clone());
        }
        if let Some(mode) = update.routing_mode {
            settings.routing_mode = mode;
        }
        if let Some(reply_cleanup) = update.reply_cleanup {
            settings.reply_cleanup = reply_cleanup;
        }
        if let Some(muted) = &update.muted_participants {
            // Muting keeps the roster, so an id outside it is a mistake worth
            // reporting rather than silently storing.
            let participants = self.store.list_channel_participants(channel_id).await?;
            for agent_id in muted {
                if !participants
                    .iter()
                    .any(|participant| &participant.agent_id == agent_id)
                {
                    return Err(CowError::Config(format!(
                        "'{agent_id}' is not a participant of this conversation"
                    )));
                }
            }
            let mut unique = Vec::with_capacity(muted.len());
            for agent_id in muted {
                if !unique.contains(agent_id) {
                    unique.push(agent_id.clone());
                }
            }
            settings.muted_participants = unique;
        }
        if let Some(model) = &update.model {
            let model = model.trim();
            if model.is_empty() {
                return Err(CowError::Config(
                    "a conversation needs a model; configure a model provider first".into(),
                ));
            }
            settings.model = model.to_string();
        }
        if let Some(provider_id) = &update.provider_id {
            // An empty id means "no provider recorded", which happens when the
            // desktop is running the offline mock.
            let provider_id = provider_id.trim();
            settings.provider_id = (!provider_id.is_empty()).then(|| provider_id.to_string());
        }
        if let Some(follows) = update.model_follows_default {
            settings.model_follows_default = follows;
        }
        if let Some(enabled) = update.worktree_enabled {
            settings.worktree_enabled = enabled;
        }
        if let Some(project_id) = &update.worktree_project_id {
            let trimmed = project_id.trim();
            settings.worktree_project_id = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        if settings.worktree_enabled && settings.worktree_project_id.is_none() {
            return Err(CowError::Config(
                "A worktree conversation needs a registered project.".into(),
            ));
        }
        settings.updated_at = chrono::Utc::now();
        self.store.update_conversation_settings(&settings).await?;
        Ok(settings)
    }

    /// Token breakdown, cache summaries, and fixed model of a conversation.
    ///
    /// Group conversations return one entry per participant; the top-level
    /// fields mirror the first participant for older callers.
    pub async fn context(&self, channel_id: &ChannelId) -> CowResult<ConversationContext> {
        self.context_with_environment(channel_id, WhereFrom::Desktop)
            .await
    }

    /// Project the conversation using the execution environment of its next turn.
    pub async fn context_with_environment(
        &self,
        channel_id: &ChannelId,
        environment: WhereFrom,
    ) -> CowResult<ConversationContext> {
        let channel = self.conversation_channel(channel_id).await?;
        let where_from = environment.for_channel(&self.store, channel_id).await?;
        let participants = self.load_participants(&channel).await?;
        if participants.is_empty() {
            return Err(CowError::Config(format!(
                "conversation '{}' has no participant",
                channel.name
            )));
        }
        let settings = self.settings(channel_id).await?;
        let agents = self.store.list_agents(&self.workspace_id).await?;
        let counter = token_counter_for_model(&settings.model);
        let default_name = resolve_default_responder(&settings, &participants)
            .0
            .map(|agent| agent.name.clone());
        let cache_conversation =
            cache_summary(&self.store.sum_llm_usage_for_channel(channel_id).await?);
        let group = participants.len() >= MIN_GROUP_PARTICIPANTS;
        let platform_context = self.worktree_platform_context(&settings, None).await;

        let mut contexts = Vec::with_capacity(participants.len());
        for agent in &participants {
            let entries = self
                .store
                .list_context_entries(channel_id, &agent.id)
                .await?;
            let system_tokens = if group {
                counter.count_message(
                    &group_system_prompt(
                        counter.as_ref(),
                        agent,
                        &participants,
                        default_name.as_deref(),
                        platform_context.as_deref(),
                        &where_from,
                        &agents,
                    )
                    .text,
                )
            } else {
                counter.count_message(
                    &conversation_system_prompt(
                        counter.as_ref(),
                        agent,
                        &where_from,
                        &agents,
                        platform_context.as_deref(),
                    )
                    .text,
                )
            };
            let projection = project_context(counter.as_ref(), system_tokens, 0, &entries);
            // What this participant's next turn would inject, without touching
            // recall statistics. An empty query leaves notes and pinned entries.
            let memory_tokens = self
                .memory
                .preview_recall(Some(channel_id), &agent.id, "")
                .await?
                .map(|recalled| recalled.tokens)
                .unwrap_or(0);
            let cache_last_run = cache_summary(
                &self
                    .store
                    .latest_run_usage_for_channel_agent(channel_id, &agent.id)
                    .await?,
            );
            contexts.push(ConversationParticipantContext {
                agent_id: agent.id.clone(),
                agent_name: agent.name.clone(),
                projection,
                memory_tokens,
                cache_last_run,
                cache_conversation: cache_conversation.clone(),
            });
        }

        let first = contexts
            .first()
            .expect("participants are checked to be non-empty");
        Ok(ConversationContext {
            channel_id: channel.id,
            agent_id: first.agent_id.clone(),
            model: settings.model,
            provider_id: settings.provider_id,
            projection: first.projection.clone(),
            cache_last_turn: first.cache_last_run.clone(),
            cache_conversation,
            participants: contexts,
        })
    }

    /// Ensure the conversation's shared checkout is ready for this turn.
    ///
    /// The first turn creates the hidden owner task the worktree record hangs
    /// from and stores it in the conversation settings; later turns reuse the
    /// record. A failure posts a notice and aborts the turn so no agent runs
    /// outside the checkout it was promised (ADR-0092).
    async fn prepare_worktree(
        &self,
        channel: &Channel,
        settings: &mut ConversationSettings,
    ) -> CowResult<Option<TaskWorktree>> {
        if !settings.worktree_enabled {
            return Ok(None);
        }
        let project_id = settings.worktree_project_id.clone().ok_or_else(|| {
            CowError::Config("A worktree conversation needs a registered project.".into())
        })?;
        let reference = self.worktrees.resolve_project(&project_id).ok_or_else(|| {
            CowError::Config(format!(
                "project '{project_id}' is not registered on this machine; choose a project in the conversation's worktree settings"
            ))
        })?;
        let owner = match settings.worktree_task_id.clone() {
            Some(owner) if self.store.get_task(&owner).await?.is_some() => owner,
            _ => {
                let task = Task::new(
                    format!("Worktree for {}", channel.name),
                    "Shared git worktree for this conversation's turns.",
                )
                .in_channel(channel.id.clone())
                .from_source(TaskSource::ConversationWorktree);
                let owner = task.id.clone();
                self.store
                    .create_task(&self.workspace_id, Some(&channel.id), &task)
                    .await?;
                settings.worktree_task_id = Some(owner.clone());
                settings.updated_at = Utc::now();
                self.store.update_conversation_settings(settings).await?;
                owner
            }
        };
        match self
            .worktrees
            .prepare_conversation(
                &owner,
                &reference.project_id,
                &reference.path,
                &reference.base_branch,
            )
            .await
        {
            Ok(record) => Ok(Some(record)),
            Err(error) => {
                self.channels
                    .post_system_notice(
                        &channel.id,
                        &format!(
                            "The worktree for this conversation could not be prepared: {error}"
                        ),
                    )
                    .await?;
                Err(error)
            }
        }
    }

    /// The platform context plus the checkout note when this conversation runs
    /// in a ready worktree.
    async fn worktree_platform_context(
        &self,
        settings: &ConversationSettings,
        extra: Option<&str>,
    ) -> Option<String> {
        let note = match (settings.worktree_enabled, &settings.worktree_task_id) {
            (true, Some(owner)) => self
                .store
                .get_worktree(owner)
                .await
                .ok()
                .flatten()
                .filter(|record| record.status == WorktreeStatus::Ready)
                .map(|record| worktree_checkout_note(&record)),
            _ => None,
        };
        match (extra, note) {
            (Some(extra), Some(note)) => Some(format!("{extra}\n\n{note}")),
            (Some(extra), None) => Some(extra.to_string()),
            (None, Some(note)) => Some(note),
            (None, None) => None,
        }
    }

    async fn conversation_channel(&self, channel_id: &ChannelId) -> CowResult<Channel> {
        let Some(channel) = self.store.get_channel(channel_id).await? else {
            return Err(CowError::Config(format!(
                "conversation '{}' was not found",
                channel_id.0
            )));
        };
        if !channel.is_conversation() {
            return Err(CowError::Config(format!(
                "'{}' is not a conversation",
                channel.name
            )));
        }
        Ok(channel)
    }

    async fn single_participant(&self, channel: &Channel) -> CowResult<AgentProfile> {
        let participants = self.store.list_channel_participants(&channel.id).await?;
        match participants.as_slice() {
            [participant] => self
                .store
                .get_agent(&participant.agent_id)
                .await?
                .ok_or_else(|| {
                    CowError::Config(format!(
                        "the agent of conversation '{}' no longer exists",
                        channel.name
                    ))
                }),
            [] => Err(CowError::Config(format!(
                "conversation '{}' has no participant",
                channel.name
            ))),
            _ => Err(CowError::Config(
                "group conversations are not supported yet".into(),
            )),
        }
    }

    async fn record_compaction_usage(
        &self,
        channel: &Channel,
        agent: &AgentProfile,
        model: &str,
        request: &ChatCompletionRequest,
        response: &cowbot_llm::ChatCompletionResponse,
    ) {
        let mut record = LlmCallRecord::new(LlmCallKind::Compact, model.to_string());
        record.channel_id = Some(channel.id.clone());
        record.agent_id = Some(agent.id.clone());
        record.usage = response.usage.clone();
        record.raw_usage = response.raw_usage.clone();
        if let Err(error) = self.store.record_llm_call(&record).await {
            tracing::warn!(error = %error, "Failed to record compaction usage");
        }
        self.record_prompt_snapshot(
            &record.id,
            request,
            LlmCallKind::Compact,
            instruction_context(request),
        )
        .await;
    }

    /// Store the sealed request behind one call, logging and continuing on
    /// failure. Usage is already persisted by the caller.
    async fn record_prompt_snapshot(
        &self,
        llm_call_id: &str,
        request: &ChatCompletionRequest,
        call_kind: LlmCallKind,
        context: SnapshotContext,
    ) {
        let snapshots = PromptSnapshotService::new(self.store.clone(), self.workspace_id.clone());
        let snapshot = seal_with_context(
            cowbot_llm::snapshot_request(&request.model, call_kind, request),
            &context,
        );
        if let Err(error) = snapshots.record(llm_call_id, &snapshot).await {
            tracing::warn!(error = %error, "Failed to record a prompt snapshot");
        }
    }

    async fn unique_name(&self, base: &str) -> CowResult<String> {
        let mut candidate = base.to_string();
        let mut suffix = 2_u32;
        while self
            .store
            .channel_name_taken(&self.workspace_id, &candidate, None)
            .await?
        {
            candidate = format!("{base} ({suffix})");
            suffix += 1;
            if suffix > 10_000 {
                return Err(CowError::Config(
                    "could not find a free conversation name".into(),
                ));
            }
        }
        Ok(candidate)
    }
}

mod compact;
mod group;
mod prompt;
mod reply;
mod router;

use prompt::*;
use router::*;

pub(crate) use prompt::{
    assemble_conversation_messages, assemble_group_messages, conversation_system_prompt,
    group_system_prompt,
};
pub(crate) use router::{resolve_default_responder, rotation_reason};

#[cfg(test)]
mod tests;
