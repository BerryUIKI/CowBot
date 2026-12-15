//! Running a channel turn inside the server (ADR-0055).
//!
//! Before this module the server could store a message that mentions an agent
//! and never answer it: the reply ran in the desktop process, and the server had
//! no LLM at all. An IM adapter needs the opposite — a bot must answer when
//! nobody's desktop is open — so this is the prerequisite for the integration
//! work.
//!
//! The turn logic itself is unchanged. [`ChannelAgentService::reply`] has always
//! taken its provider, tool registry, and model as arguments; the CLI constructs
//! all three itself. What was missing was a place to run it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use cowbot_bus::EventBus;
use cowbot_core::agent::AgentId;
use cowbot_core::channel::{ChannelId, ChannelMessage, Sender};
use cowbot_core::conversation::TurnId;
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::{UserId, WorkspaceId};
use cowbot_core::usage::TokenUsage;
use cowbot_llm::{
    token_counter_for_model, CancelSignal, ChatCompletionRequest, ChatCompletionResponse,
    CompletionOutcome, LlmProvider, StreamChunk,
};
use cowbot_service::{
    ChannelAgentService, ChannelTurnOptions, CreditService, ParticipantCapacity, Reservation,
    SessionDecisions, TurnUsage, WhereFrom,
};
use cowbot_store::Store;
use cowbot_tools::{
    CodeExecutionTool, ReadFileTool, SubprocessSandbox, ToolRegistry, WriteFileTool,
};
use tracing::{info, warn};

use crate::config::{ServerLlmConfig, ServerProfile};

/// Each reply invocation has its own meter, shared by all its provider calls.
struct ReplyMeter {
    provider: Arc<dyn LlmProvider>,
    model: String,
    usage: Mutex<TurnUsage>,
}

impl ReplyMeter {
    fn check_model(&self, request: &ChatCompletionRequest) -> CowResult<()> {
        if request.model != self.model {
            return Err(CowError::Config(
                "The conversation model changed; resend the message.".into(),
            ));
        }
        Ok(())
    }

    fn record(&self, usage: Option<&TokenUsage>) {
        let Some(usage) = usage else {
            warn!(model = %self.model, "Provider returned no usage for a hosted completion");
            return;
        };
        let mut total = self.usage.lock().unwrap();
        total.uncached_input_tokens += u64::from(usage.uncached_input_tokens);
        total.cached_input_tokens += u64::from(usage.cached_input_tokens);
        total.output_tokens += u64::from(usage.output_tokens);
    }
}

#[async_trait::async_trait]
impl LlmProvider for ReplyMeter {
    fn name(&self) -> &str {
        self.provider.name()
    }

    async fn chat_complete(
        &self,
        request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        self.check_model(request)?;
        let response = self.provider.chat_complete(request).await?;
        self.record(response.usage.as_ref());
        Ok(response)
    }

    async fn chat_stream(
        &self,
        request: &ChatCompletionRequest,
        cancel: &CancelSignal,
        on_chunk: &mut (dyn FnMut(StreamChunk) + Send),
    ) -> CowResult<CompletionOutcome> {
        self.check_model(request)?;
        let outcome = self.provider.chat_stream(request, cancel, on_chunk).await?;
        self.record(outcome.usage.as_ref());
        Ok(outcome)
    }
}

/// Answers the channel turns that mention agents.
///
/// One executor serves the whole process. It is deliberately not built per
/// request: [`ChannelAgentService`] owns the open-turn registry and the
/// compaction branch locks, so a per-request instance would give every request
/// its own copy and silently break both `cancel_turn` and the "one compaction at
/// a time per branch" guarantee.
///
/// The service is workspace-scoped, so the executor keeps one per workspace
/// behind a `Mutex`. The lock is held only long enough to look the entry up.
pub struct TurnExecutor {
    pub(crate) store: Store,
    bus: EventBus,
    pub(crate) llm: Arc<dyn LlmProvider>,
    pub(crate) model: String,
    /// Usable input window the capacity check enforces, when the deployment
    /// declared one. Without it a full branch surfaces as a turn failure
    /// instead of a skip, which is the same degradation a group has when the
    /// desktop passes no window.
    usable_window: Option<u32>,
    /// Output limit the deployment declared, used only to bound a credit hold.
    max_output_tokens: Option<u32>,
    /// Host tools for self-hosted deployments only (ADR-0078).
    pub(crate) tools: ToolRegistry,
    pub(crate) session_decisions: Arc<SessionDecisions>,
    /// The directory the file tools and the sandbox are rooted at.
    ///
    /// Kept as well as used, because an inbound attachment has to land under the
    /// same root for the path the message names to be one a tool can open
    /// (ADR-0060).
    root: PathBuf,
    /// How long an approval waits for a person before it lapses (ADR-0060).
    approval_timeout: std::time::Duration,
    /// Prices and charges the account that sent the message.
    pub(crate) credits: CreditService,
    services: Mutex<HashMap<WorkspaceId, Arc<ChannelAgentService>>>,
}

impl std::fmt::Debug for TurnExecutor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TurnExecutor")
            .field("model", &self.model)
            .field("tools", &self.tools.definitions().len())
            .finish_non_exhaustive()
    }
}

impl TurnExecutor {
    /// Build an executor for a deployment that configured an LLM.
    ///
    /// Uses the default self-hosted profile and approval timeout. Deployments
    /// pass their configured profile to [`Self::with_approval_timeout`].
    pub async fn new(
        store: Store,
        bus: EventBus,
        config: &ServerLlmConfig,
        workspace_dir: &Path,
    ) -> std::io::Result<Arc<Self>> {
        Self::with_approval_timeout(
            store,
            bus,
            config,
            workspace_dir,
            std::time::Duration::from_secs(300),
            ServerProfile::SelfHosted,
        )
        .await
    }

    /// Build an executor whose approvals wait `approval_timeout`.
    ///
    /// A server that asks over a messaging app needs longer than the desktop's
    /// five minutes: the card is on somebody's phone, and an approval that lapses
    /// while they are reading it denies a tool call for no reason they can see.
    pub async fn with_approval_timeout(
        store: Store,
        bus: EventBus,
        config: &ServerLlmConfig,
        workspace_dir: &Path,
        approval_timeout: std::time::Duration,
        profile: ServerProfile,
    ) -> std::io::Result<Arc<Self>> {
        Self::with_provider(
            store,
            bus,
            config.provider(),
            config.model.clone(),
            config.context_window,
            config.max_output_tokens,
            workspace_dir,
            approval_timeout,
            profile,
        )
        .await
    }

    /// Build an executor over a provider the caller supplies.
    ///
    /// A test needs a provider it scripted — a turn that pauses mid-stream so a
    /// stop can land on it — and a deployment's provider comes from
    /// configuration. Everything else is identical, so the constructor takes
    /// both instead of a second copy of the wiring.
    #[allow(clippy::too_many_arguments)]
    pub async fn with_provider(
        store: Store,
        bus: EventBus,
        llm: Arc<dyn LlmProvider>,
        model: String,
        context_window: Option<u32>,
        max_output_tokens: Option<u32>,
        workspace_dir: &Path,
        approval_timeout: std::time::Duration,
        profile: ServerProfile,
    ) -> std::io::Result<Arc<Self>> {
        std::fs::create_dir_all(workspace_dir)?;
        let root = workspace_dir.to_path_buf();

        let mut tools = ToolRegistry::new();
        if matches!(profile, ServerProfile::SelfHosted) {
            let sandbox = Arc::new(SubprocessSandbox::new(Some(root.clone())));
            tools.register(Arc::new(CodeExecutionTool::new(sandbox)));
            tools.register(Arc::new(ReadFileTool::new(Some(root.clone()))));
            tools.register(Arc::new(WriteFileTool::new(Some(root.clone()))));
        }

        Ok(Arc::new(Self {
            store: store.clone(),
            bus,
            llm,
            model,
            usable_window: cowbot_core::conversation::usable_window(
                context_window,
                max_output_tokens,
            ),
            max_output_tokens,
            tools,
            session_decisions: SessionDecisions::new(),
            root,
            approval_timeout,
            credits: CreditService::free(store.clone()),
            services: Mutex::new(HashMap::new()),
        }))
    }

    /// Attach the credit service a hosted deployment charges turns with.
    pub fn with_credits(mut self: Arc<Self>, credits: CreditService) -> Arc<Self> {
        let inner = Arc::get_mut(&mut self).expect("an executor is attached before it is shared");
        inner.credits = credits;
        self
    }

    /// The model every turn is answered with.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The directory this deployment's file tools and sandbox are rooted at.
    pub fn workspace_root(&self) -> &Path {
        &self.root
    }

    /// How long an approval waits for a person.
    pub fn approval_timeout(&self) -> std::time::Duration {
        self.approval_timeout
    }

    /// The input window the capacity check enforces, when one was configured.
    pub fn usable_window(&self) -> Option<u32> {
        self.usable_window
    }

    /// Prompt and output bounds a reservation is computed from.
    ///
    /// The real prompt is built inside the service, so this is a bound rather
    /// than the number that will be used; the settle step charges the actual
    /// usage. A deployment without a declared window gets a modest fixed
    /// allowance so a hold still bounds the turn.
    pub(crate) fn turn_bounds(&self) -> (u64, u64) {
        (
            u64::from(self.usable_window.unwrap_or(32_000)),
            u64::from(self.max_output_tokens.unwrap_or(4_096)),
        )
    }

    /// Give back a hold that produced no charge.
    async fn release_hold(&self, payer: &UserId, reservation: Reservation) {
        if let Err(error) = self.credits.release(payer, reservation).await {
            warn!(error = %error, "Could not release a turn's credit hold");
        }
    }

    /// The tool names this executor offers, for tests and for the startup log.
    pub fn tool_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .tools
            .definitions()
            .into_iter()
            .map(|definition| definition.name)
            .collect();
        names.sort();
        names
    }

    /// The service for one workspace, created on first use.
    ///
    /// Shared so the open-turn registry and the branch locks are the same
    /// objects for every request.
    pub(crate) fn service(&self, workspace_id: &WorkspaceId) -> Arc<ChannelAgentService> {
        let mut services = self
            .services
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        services
            .entry(workspace_id.clone())
            .or_insert_with(|| {
                Arc::new(
                    ChannelAgentService::new(
                        self.store.clone(),
                        self.bus.clone(),
                        workspace_id.clone(),
                    )
                    .with_session_decisions(Some(self.session_decisions.clone())),
                )
            })
            .clone()
    }

    /// Tool-schema tokens each participant pays in every request, paired with
    /// the declared window.
    ///
    /// Empty when the deployment declared no window, which makes the service
    /// skip the capacity check rather than guess one.
    async fn participant_capacity(
        &self,
        workspace_id: &WorkspaceId,
        channel_id: &ChannelId,
    ) -> Vec<ParticipantCapacity> {
        let Some(usable_window) = self.usable_window else {
            return Vec::new();
        };
        let Ok(agents) = self.store.list_agents(workspace_id).await else {
            return Vec::new();
        };
        let counter = token_counter_for_model(&self.model);
        let Some(channel) = self.store.get_channel(channel_id).await.ok().flatten() else {
            return Vec::new();
        };
        let participants: Vec<AgentId> = if channel.is_conversation() {
            match self.store.list_channel_participants(channel_id).await {
                Ok(participants) if !participants.is_empty() => participants
                    .into_iter()
                    .map(|participant| participant.agent_id)
                    .collect(),
                _ => channel.agent_id.clone().into_iter().collect(),
            }
        } else {
            return Vec::new();
        };

        participants
            .into_iter()
            .filter_map(|agent_id| {
                let agent = agents.iter().find(|agent| agent.id == agent_id)?;
                let tool_tokens = serde_json::to_string(&self.tools.definitions_for(&agent.tools))
                    .map(|serialized| counter.count(&serialized))
                    .unwrap_or(0);
                Some(ParticipantCapacity {
                    agent_id: agent.id.clone(),
                    usable_window,
                    tool_tokens,
                })
            })
            .collect()
    }

    /// Answer `message` on behalf of the agents it mentions.
    ///
    /// Runs in the caller's task; [`Self::spawn_reply`] is the version a request
    /// handler uses so it can answer the client immediately.
    pub async fn reply(&self, channel_id: &ChannelId, message: &ChannelMessage) -> CowResult<()> {
        let Some(workspace_id) = self.store.channel_workspace(channel_id).await? else {
            // The channel was deleted between the post and the turn. Nothing to
            // answer, and no one to tell.
            return Ok(());
        };

        // Whoever sent the message pays for the answer. A bridged IM message
        // carries the integration principal's account, so the same rule covers
        // it: the person a turn acts for bears its cost.
        let payer = match &message.sender {
            Sender::User(id) if self.credits.policy().is_enforced() => Some(UserId(id.clone())),
            _ => None,
        };
        let mut billing = None;
        if let Some(payer) = payer {
            let model = if self
                .store
                .get_channel(channel_id)
                .await?
                .is_some_and(|channel| channel.is_conversation())
            {
                self.store
                    .get_conversation_settings(channel_id)
                    .await?
                    .ok_or_else(|| {
                        CowError::Config(format!("conversation '{}' has no settings", channel_id.0))
                    })?
                    .model
            } else {
                self.model.clone()
            };
            crate::config::require_model_price(self.credits.prices(), &model)
                .map_err(CowError::Config)?;
            // The exact prompt is built inside the service, so the hold uses
            // the configured window as a generous bound rather than a guess.
            let (prompt_bound, output_bound) = self.turn_bounds();
            match self
                .credits
                .reserve(&payer, &model, prompt_bound, output_bound)
                .await?
            {
                Some(held) => {
                    billing = Some((
                        payer,
                        held,
                        Arc::new(ReplyMeter {
                            provider: self.llm.clone(),
                            model,
                            usage: Mutex::default(),
                        }),
                    ));
                }
                None => {
                    // No money, no upstream call: the notice is the whole
                    // answer and nothing reached a provider.
                    warn!(
                        channel = %channel_id.0,
                        "Refused a server-side turn: the sender's credit is empty"
                    );
                    return cowbot_service::post_credit_notice(&self.store, &self.bus, channel_id)
                        .await;
                }
            }
        }

        let provider: Arc<dyn LlmProvider> = match &billing {
            Some((_, _, meter)) => meter.clone(),
            None => self.llm.clone(),
        };
        let service = self.service(&workspace_id);
        let capacity = self.participant_capacity(&workspace_id, channel_id).await;
        let outcome = service
            .reply(
                channel_id,
                message,
                provider,
                self.tools.clone(),
                &self.model,
                &ChannelTurnOptions {
                    participant_capacity: capacity,
                    approval_timeout: Some(self.approval_timeout),
                    // A turn this process answers serves a shared workspace
                    // (ADR-0074). A bridged channel overrides this with its own
                    // platform inside the service, which is the more specific
                    // fact.
                    where_from: WhereFrom::Server,
                    ..ChannelTurnOptions::default()
                },
            )
            .await;
        if let Some((payer, reservation, meter)) = billing {
            let usage = *meter.usage.lock().unwrap();
            let cost = self.credits.price(&meter.model).cost_uc(
                usage.uncached_input_tokens,
                usage.cached_input_tokens,
                usage.output_tokens,
            );
            if cost == 0 {
                self.release_hold(&payer, reservation).await;
            } else {
                match self
                    .credits
                    .settle(&payer, reservation, &meter.model, usage, &message.id)
                    .await
                {
                    Ok(Some(_)) => {}
                    // A retry took a fresh hold, but the message was already charged.
                    Ok(None) => self.release_hold(&payer, reservation).await,
                    Err(error) => warn!(error = %error, "Could not settle a turn's credit"),
                }
            }
        }
        let report = outcome?;
        if report.is_empty() {
            return Ok(());
        }
        info!(
            channel = %channel_id.0,
            addressed = report.agents.len(),
            replied = report.replied.len(),
            failed = report.failed.len(),
            skipped = report.skipped.len(),
            "Answered a server-side channel turn"
        );
        for agent in &report.failed {
            warn!(channel = %channel_id.0, agent = %agent.0, "An agent failed in a channel turn");
        }
        for agent in &report.skipped {
            warn!(channel = %channel_id.0, agent = %agent.0, "An agent was skipped: its context is full");
        }
        Ok(())
    }

    /// Stop one live turn this process started.
    ///
    /// Looks the turn up in the workspace's shared service, the same object the
    /// turn registered with, so a stop reaches the turn instead of a copy of
    /// its registry. Returns `false` for an unknown or already finished turn —
    /// the client treats that as "nothing to stop", not as a failure.
    pub fn cancel_turn(&self, workspace_id: &WorkspaceId, turn_id: &TurnId) -> bool {
        self.service(workspace_id).cancel_turn(turn_id)
    }

    /// Start [`Self::reply`] in the background and return at once.
    ///
    /// A turn can take far longer than a client will wait, so the request path
    /// stores the message, starts this, and returns. The answer reaches every
    /// client through the existing `MessagePosted` event on the workspace
    /// socket, which is what makes this a change the desktop and the IM adapter
    /// both see without a new protocol.
    pub fn spawn_reply(self: &Arc<Self>, channel_id: ChannelId, message: ChannelMessage) {
        let executor = self.clone();
        tokio::spawn(async move {
            if let Err(error) = executor.reply(&channel_id, &message).await {
                // A turn that cannot start is reported, never swallowed: the
                // client is waiting for an answer that will not come.
                warn!(
                    channel = %channel_id.0,
                    error = %error,
                    "A server-side channel turn failed to run"
                );
                if let Err(notice_error) = executor
                    .post_failure_notice(&channel_id, &error.to_string())
                    .await
                {
                    warn!(error = %notice_error, "Failed to post a turn failure notice");
                }
            }
        });
    }

    /// Tell the channel a turn could not run, so the user is not left guessing.
    async fn post_failure_notice(&self, channel_id: &ChannelId, error: &str) -> CowResult<()> {
        // `post_system_notice` is crate-private to the service; a system sender
        // through the public posting method is the same message.
        cowbot_service::ChannelService::new(self.store.clone(), self.bus.clone())
            .post_message(
                channel_id,
                cowbot_core::channel::Sender::System,
                format!("This turn could not run: {error}"),
            )
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cowbot_core::agent::AgentProfile;
    use cowbot_service::bootstrap_local;

    use std::sync::atomic::{AtomicU32, Ordering};
    use tokio::sync::Notify;

    #[derive(Default)]
    struct GatedProvider {
        calls: AtomicU32,
        first_entered: Notify,
        release_first: Notify,
    }

    #[async_trait::async_trait]
    impl LlmProvider for GatedProvider {
        fn name(&self) -> &str {
            "gated-test"
        }

        async fn chat_complete(
            &self,
            _: &ChatCompletionRequest,
        ) -> CowResult<ChatCompletionResponse> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if call == 0 {
                self.first_entered.notify_one();
                self.release_first.notified().await;
            }
            Ok(ChatCompletionResponse {
                content: Some("Test reply".into()),
                tool_calls: vec![],
                finish_reason: None,
                usage: Some(TokenUsage {
                    uncached_input_tokens: 10 + call * 20,
                    cached_input_tokens: 4,
                    output_tokens: 3,
                    ..TokenUsage::default()
                }),
                raw_usage: None,
            })
        }
    }

    async fn billed_executor(store: &Store, provider: Arc<GatedProvider>) -> Arc<TurnExecutor> {
        let directory = tempfile::tempdir().unwrap();
        let credits = CreditService::new(
            store.clone(),
            cowbot_service::CreditPolicy::Enforced,
            crate::config::parse_pricing(r#"{"mock":{"input":1,"output":2,"cached":0.5}}"#)
                .unwrap(),
        );
        TurnExecutor::with_provider(
            store.clone(),
            EventBus::default_bus(),
            provider,
            "mock".into(),
            None,
            None,
            directory.path(),
            std::time::Duration::from_secs(5),
            ServerProfile::Hosted,
        )
        .await
        .unwrap()
        .with_credits(credits)
    }

    async fn store_with_workspace() -> (Store, WorkspaceId) {
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let context = bootstrap_local(&store).await.unwrap();
        (store, context.workspace.id)
    }

    async fn executor(store: Store) -> Arc<TurnExecutor> {
        executor_for_profile(store, ServerProfile::SelfHosted).await
    }

    async fn executor_for_profile(store: Store, profile: ServerProfile) -> Arc<TurnExecutor> {
        let directory = tempfile::tempdir().unwrap();
        let config = ServerLlmConfig {
            protocol: crate::config::ServerLlmProtocol::Mock,
            base_url: None,
            api_key: None,
            model: "mock".to_string(),
            context_window: None,
            max_output_tokens: None,
        };
        TurnExecutor::with_approval_timeout(
            store,
            EventBus::default_bus(),
            &config,
            directory.path(),
            std::time::Duration::from_secs(300),
            profile,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn one_service_per_workspace_is_reused() {
        // The cache is what keeps cancel_turn and the compaction locks working:
        // a per-request service would give each request its own registry.
        let (store, workspace_id) = store_with_workspace().await;
        let executor = executor(store).await;

        let first = executor.service(&workspace_id);
        let second = executor.service(&workspace_id);
        assert!(Arc::ptr_eq(&first, &second));

        let other = executor.service(&WorkspaceId::new("another-workspace"));
        assert!(!Arc::ptr_eq(&first, &other));
    }

    #[tokio::test]
    async fn the_tool_profile_is_the_narrow_one() {
        // A server turn must not reach the desktop's workspace tools: they
        // assume a local project folder the server does not have.
        let (store, _) = store_with_workspace().await;
        let executor = executor(store).await;
        assert_eq!(
            executor.tool_names(),
            vec![
                "execute_code".to_string(),
                "read_file".to_string(),
                "write_file".to_string()
            ]
        );
    }

    #[tokio::test]
    async fn a_channel_that_no_longer_exists_is_not_an_error() {
        // The channel can be deleted between the post and the turn; that is a
        // no-op rather than a failure to report.
        let (store, _) = store_with_workspace().await;
        let executor = executor(store).await;
        let message = ChannelMessage::new(
            ChannelId::new("missing-channel"),
            cowbot_core::channel::Sender::User("someone".to_string()),
            "@Anyone hello",
        );
        executor
            .reply(&ChannelId::new("missing-channel"), &message)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_self_hosted_turn_answers_a_mention() {
        assert_mention_is_answered(ServerProfile::SelfHosted).await;
    }

    #[tokio::test]
    async fn a_hosted_turn_answers_without_host_tools() {
        assert_mention_is_answered(ServerProfile::Hosted).await;
    }

    async fn assert_mention_is_answered(profile: ServerProfile) {
        // The whole point of S0: a message that mentions an agent produces an
        // agent message, with no desktop in the loop. The mock provider echoes,
        // so this runs without a key.
        let (store, workspace_id) = store_with_workspace().await;
        let agent = AgentProfile::new("Helper", "assistant", "answer questions", "a test agent");
        store.upsert_agent(&workspace_id, &agent).await.unwrap();
        let channel = cowbot_service::ChannelService::new(store.clone(), EventBus::default_bus())
            .create_channel(&workspace_id, "general", "test channel")
            .await
            .unwrap();
        let executor = executor_for_profile(store.clone(), profile).await;
        if profile.is_hosted() {
            assert!(executor.tool_names().is_empty());
        }

        let message = cowbot_service::ChannelService::new(store.clone(), EventBus::default_bus())
            .post_thread_message(
                &channel.id,
                cowbot_core::channel::Sender::User("someone".to_string()),
                &format!("@{} what is the plan?", agent.name),
                None,
            )
            .await
            .unwrap();

        executor.reply(&channel.id, &message).await.unwrap();

        let messages = store.list_messages(&channel.id, 50).await.unwrap();
        let answered = messages
            .iter()
            .any(|stored| matches!(stored.sender, cowbot_core::channel::Sender::Agent(_)));
        assert!(answered, "the agent's answer should be in the timeline");
    }

    #[tokio::test]
    async fn an_empty_wallet_refuses_a_turn_before_the_provider_runs() {
        // The regression that protects money: no balance means no upstream
        // call at all, and the channel is told why instead of going silent.
        let (store, workspace_id) = store_with_workspace().await;
        let agent = AgentProfile::new("Helper", "assistant", "answer questions", "a test agent");
        store.upsert_agent(&workspace_id, &agent).await.unwrap();
        let channel = cowbot_service::ChannelService::new(store.clone(), EventBus::default_bus())
            .create_channel(&workspace_id, "general", "test channel")
            .await
            .unwrap();
        let provider = Arc::new(GatedProvider::default());
        provider.release_first.notify_one();
        let executor = billed_executor(&store, provider.clone()).await;

        let message = cowbot_service::ChannelService::new(store.clone(), EventBus::default_bus())
            .post_thread_message(
                &channel.id,
                cowbot_core::channel::Sender::User("someone".to_string()),
                &format!("@{} what is the plan?", agent.name),
                None,
            )
            .await
            .unwrap();

        executor.reply(&channel.id, &message).await.unwrap();

        let messages = store.list_messages(&channel.id, 50).await.unwrap();
        let refused = messages.iter().any(|stored| {
            stored.sender == cowbot_core::channel::Sender::System
                && stored.content.contains("credit is empty")
        });
        assert!(refused, "the channel should say the credit is empty");
        let answered = messages
            .iter()
            .any(|stored| matches!(stored.sender, cowbot_core::channel::Sender::Agent(_)));
        assert!(!answered, "no agent may answer without credit");
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            store
                .credit_ledger(&UserId("someone".into()), 10, 0)
                .await
                .unwrap()
                .0,
            0
        );
    }

    #[tokio::test]
    async fn an_unpriced_conversation_model_never_reaches_the_provider() {
        let (store, workspace_id) = store_with_workspace().await;
        let agent = AgentProfile::new("Helper", "assistant", "answer questions", "a test agent");
        store.upsert_agent(&workspace_id, &agent).await.unwrap();
        let conversation = cowbot_service::ConversationService::new(
            store.clone(),
            EventBus::default_bus(),
            workspace_id,
        )
        .create(None, &agent.id, None, "unpriced")
        .await
        .unwrap();
        let provider = Arc::new(GatedProvider::default());
        provider.release_first.notify_one();
        let executor = billed_executor(&store, provider.clone()).await;
        let message = ChannelMessage::new(
            conversation.id.clone(),
            Sender::User("someone".into()),
            "hello",
        );
        let error = executor
            .reply(&conversation.id, &message)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("'unpriced'"));
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn overlapping_turns_charge_only_their_own_senders() {
        let (store, workspace_id) = store_with_workspace().await;
        let channels = cowbot_service::ChannelService::new(store.clone(), EventBus::default_bus());
        let channel = channels
            .create_channel(&workspace_id, "general", "test channel")
            .await
            .unwrap();
        let provider = Arc::new(GatedProvider::default());
        let executor = billed_executor(&store, provider.clone()).await;
        let mut turns = Vec::new();
        const BALANCE: i64 = 5_000_000;
        for name in ["First", "Second"] {
            let agent = AgentProfile::new(name, "assistant", "answer questions", "a test agent");
            store.upsert_agent(&workspace_id, &agent).await.unwrap();
            let sender = UserId::random();
            store
                .create_user(&cowbot_core::identity::User {
                    id: sender.clone(),
                    name: name.into(),
                    email: format!("{name}@example.com"),
                    password_hash: "hash".into(),
                    avatar: String::new(),
                    created_at: chrono::Utc::now(),
                })
                .await
                .unwrap();
            executor
                .credits
                .grant_signup(&sender, BALANCE)
                .await
                .unwrap();
            let message = channels
                .post_thread_message(
                    &channel.id,
                    Sender::User(sender.0.clone()),
                    &format!("@{name} hello"),
                    None,
                )
                .await
                .unwrap();
            turns.push((sender, message));
        }
        let (_, first) = &turns[0];
        let (_, second) = &turns[1];
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let first_reply = executor.reply(&channel.id, first);
            let second_reply = async {
                provider.first_entered.notified().await;
                executor.reply(&channel.id, second).await.unwrap();
                provider.release_first.notify_one();
            };
            let (result, ()) = tokio::join!(first_reply, second_reply);
            result.unwrap();
        })
        .await
        .expect("both replies must reach the provider without serializing the channel");

        assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
        for ((sender, message), charge) in turns.iter().zip([18, 38]) {
            let account = store.credit_account(sender).await.unwrap();
            assert_eq!(account.balance_uc, BALANCE - charge);
            assert_eq!(account.reserved_uc, 0);
            let (_, ledger) = store.credit_ledger(sender, 10, 0).await.unwrap();
            let usage: Vec<_> = ledger
                .iter()
                .filter(|entry| entry.kind == cowbot_core::credit::CreditLedgerKind::Usage)
                .collect();
            assert_eq!(usage.len(), 1);
            assert_eq!(usage[0].amount_uc, -charge);
            assert_eq!(usage[0].reference.as_deref(), Some(message.id.as_str()));
        }
    }
}
