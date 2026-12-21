#[tokio::test]
async fn server_group_preview_matches_the_turns_system_message() {
    let fixture = group_fixture(None).await;
    let agent = &fixture.participants[0];
    let workspace = fixture
        .store
        .channel_workspace(&fixture.channel.id)
        .await
        .unwrap()
        .unwrap();
    let environment = cowbot_service::WhereFrom::Server;
    let preview = cowbot_service::PreviewService::new(fixture.store.clone(), workspace)
        .with_environment(environment.clone())
        .conversation(
            &fixture.channel.id,
            &agent.id,
            Some("@Planner Plan this"),
            Some("device-only project"),
            false,
            &[],
        )
        .await
        .unwrap();
    let llm = Arc::new(RecordingLlm::new());
    let message = post_user(&fixture.channels, &fixture.channel, "@Planner Plan this").await;
    fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            llm.clone(),
            ToolRegistry::new(),
            &ChannelTurnOptions {
                where_from: environment,
                ..options()
            },
        )
        .await
        .unwrap();
    let requests = llm.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].messages[0].content,
        preview.plan.messages[0].content
    );
}

/// Append entries large enough that the compaction split has something to do.
async fn seed_large_entries(
    store: &Store,
    channel: &Channel,
    agent_id: &AgentId,
    count: usize,
) -> Vec<ContextEntry> {
    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let role = if index % 2 == 0 {
            ContextRole::User
        } else {
            ContextRole::Assistant
        };
        let mut entry = ContextEntry::new(
            channel.id.clone(),
            agent_id.clone(),
            role,
            format!("turn {index} {}", "x".repeat(4_000)),
        );
        entry.recount();
        store.append_context_entry(&entry).await.unwrap();
        entries.push(entry);
    }
    entries
}

/// The split the service computes for its estimator-counted test model.
///
/// `recording-model` is unrecognized, so entries cost their persisted estimate
/// plus one message-framing allowance each (ADR-0035).
fn service_split(entries: &[ContextEntry]) -> usize {
    compaction_split_by(entries, |entry| {
        entry.tokens.saturating_add(MESSAGE_OVERHEAD_TOKENS)
    })
}

fn agent_replies(messages: &[ChannelMessage]) -> Vec<AgentId> {
    messages
        .iter()
        .filter_map(|message| match &message.sender {
            Sender::Agent(id) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

struct FailingLlm {
    fail_on: String,
}

enum RouterReply {
    Json(&'static str),
    Error,
}

struct RouterLlm {
    reply: RouterReply,
    requests: Mutex<Vec<ChatCompletionRequest>>,
}

impl RouterLlm {
    fn new(reply: RouterReply) -> Self {
        Self {
            reply,
            requests: Mutex::new(Vec::new()),
        }
    }

    fn router_requests(&self) -> Vec<ChatCompletionRequest> {
        self.requests.lock().unwrap().clone()
    }
}

fn router_response(content: Option<String>) -> ChatCompletionResponse {
    ChatCompletionResponse {
        content,
        tool_calls: Vec::new(),
        finish_reason: Some("stop".to_string()),
        usage: Some(TokenUsage {
            uncached_input_tokens: 60,
            cached_input_tokens: 40,
            output_tokens: 5,
            ..TokenUsage::default()
        }),
        raw_usage: None,
    }
}

#[async_trait]
impl LlmProvider for RouterLlm {
    fn name(&self) -> &str {
        "router"
    }

    async fn chat_complete(
        &self,
        request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        let routing = request
            .messages
            .first()
            .map(|message| {
                message
                    .content
                    .starts_with("You route messages in a group conversation")
            })
            .unwrap_or(false);
        if routing {
            self.requests.lock().unwrap().push(request.clone());
            return match self.reply {
                RouterReply::Json(content) => Ok(router_response(Some(content.to_string()))),
                RouterReply::Error => {
                    Err(CowError::Agent("router provider unavailable".to_string()))
                }
            };
        }
        Ok(router_response(Some("agent answer".to_string())))
    }
}

#[async_trait]
impl LlmProvider for FailingLlm {
    fn name(&self) -> &str {
        "failing"
    }

    async fn chat_complete(
        &self,
        request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        let system = request
            .messages
            .first()
            .map(|message| message.content.as_str())
            .unwrap_or_default();
        if system.contains(&self.fail_on) {
            return Err(CowError::Agent(format!(
                "{} failed in the test",
                self.fail_on
            )));
        }
        Ok(ChatCompletionResponse {
            content: Some("still here".to_string()),
            tool_calls: Vec::new(),
            finish_reason: Some("stop".to_string()),
            usage: None,
            raw_usage: None,
        })
    }
}

#[tokio::test]
async fn conversation_creation_assigns_a_fixed_model_and_participant() {
    let (_, agent, service, _, channel) = setup().await;
    assert_eq!(
        channel.kind,
        cowbot_core::conversation::ChannelKind::Conversation
    );
    assert!(channel.is_conversation());

    let settings = service.settings(&channel.id).await.unwrap();
    assert_eq!(settings.model, "recording-model");
    assert_eq!(settings.provider_id.as_deref(), Some("provider-1"));
    assert_eq!(settings.mode, ConversationMode::Single);
    assert!(!settings.auto_compact);

    let context = service.context(&channel.id).await.unwrap();
    assert_eq!(context.agent_id, agent.id);
    assert_eq!(context.model, "recording-model");
    assert_eq!(context.projection.active_entries, 0);
    assert!(context.projection.system_tokens > 0);
    // An unrecognized model is counted with the character estimator and says so.
    assert_eq!(context.projection.token_source, TokenSource::Estimate);
    assert_eq!(
        context.projection.token_counter.as_deref(),
        Some("character estimate")
    );
    assert!(context.projection.is_estimated());
}

#[tokio::test]
async fn context_counts_entries_with_the_conversation_model_tokenizer() {
    let (store, agent, service, _, _) = setup().await;
    let channel = service
        .create(Some("Counting"), &agent.id, None, "gpt-4o")
        .await
        .unwrap();

    let mut entry = ContextEntry::new(
        channel.id.clone(),
        agent.id.clone(),
        ContextRole::User,
        "hello world",
    );
    // The persisted estimate is model-independent and must not drive the meter.
    entry.tokens = 999;
    store.append_context_entry(&entry).await.unwrap();

    let context = service.context(&channel.id).await.unwrap();
    assert_eq!(context.projection.token_source, TokenSource::Tiktoken);
    assert_eq!(
        context.projection.token_counter.as_deref(),
        Some("o200k_base")
    );
    assert!(!context.projection.is_estimated());
    // `o200k_base` counts "hello world" as two tokens, plus message framing.
    assert_eq!(
        context.projection.latest_tokens,
        2 + MESSAGE_OVERHEAD_TOKENS
    );
    assert!(context.projection.system_tokens > 0);
}

#[tokio::test]
async fn replies_build_an_append_only_message_history() {
    let (_, _, service, channels, channel) = setup().await;
    let llm = Arc::new(RecordingLlm::new());

    service
        .reply(
            &channel.id,
            &user_message(&channel, "first question"),
            llm.clone(),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    service
        .reply(
            &channel.id,
            &user_message(&channel, "second question"),
            llm.clone(),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    let requests = llm.requests();
    let second = &requests[requests.len() - 1];
    assert_eq!(second.messages[0].role, cowbot_llm::ChatRole::System);
    assert!(
        second.messages[0].content.contains("coder")
            || second.messages[0].content.contains("Coder")
    );
    assert_eq!(second.messages[1].content, "first question");
    assert_eq!(second.messages[2].content, "answer 1");
    assert_eq!(second.messages[3].content, "second question");
    assert_eq!(
        second.messages[3].role,
        cowbot_llm::ChatRole::User,
        "the latest message is a user turn, not a rendered transcript"
    );

    let context = service.context(&channel.id).await.unwrap();
    assert_eq!(context.projection.active_entries, 4);
    assert!(context.projection.latest_tokens > 0);

    let messages = channels.list_messages(&channel.id, 50).await.unwrap();
    let agent_replies = messages
        .iter()
        .filter(|message| matches!(message.sender, Sender::Agent(_)))
        .count();
    assert_eq!(
        agent_replies, 2,
        "display messages stay separate from context"
    );
}

#[tokio::test]
async fn usage_is_attributed_to_the_conversation_channel() {
    let (store, _, service, _, channel) = setup().await;
    let llm = Arc::new(RecordingLlm::new());

    service
        .reply(
            &channel.id,
            &user_message(&channel, "question"),
            llm.clone(),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    service
        .reply(
            &channel.id,
            &user_message(&channel, "another"),
            llm.clone(),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    let context = service.context(&channel.id).await.unwrap();
    assert_eq!(context.cache_last_turn.cached_input_tokens, 80);
    assert_eq!(context.cache_last_turn.total_input_tokens, 100);
    assert_eq!(context.cache_conversation.cached_input_tokens, 160);
    assert_eq!(context.cache_conversation.total_input_tokens, 200);

    let totals = store.sum_llm_usage_for_channel(&channel.id).await.unwrap();
    assert_eq!(totals.calls, 2);
}

#[tokio::test]
async fn a_single_conversation_skips_a_full_branch_instead_of_overrunning() {
    // The single-participant path has no routing step, so nothing checks the
    // branch after routing the way a group does. Without a check here a server
    // turn would send a request larger than the window and fail opaquely
    // (ADR-0055). This pins the skip and the notice.
    let (store, agent, service, channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;

    let llm = Arc::new(RecordingLlm::new());
    let message = post_user(&channels, &channel, "one more question").await;
    let mut turn_options = options();
    // A window far smaller than the branch, so the check must trip.
    turn_options.participant_capacity = vec![ParticipantCapacity {
        agent_id: agent.id.clone(),
        usable_window: 1_000,
        tool_tokens: 0,
    }];

    let report = service
        .reply(
            &channel.id,
            &message,
            llm.clone(),
            ToolRegistry::new(),
            &turn_options,
        )
        .await
        .unwrap();

    assert_eq!(report.skipped, vec![agent.id.clone()]);
    assert!(report.replied.is_empty());
    // The model was never called: the check runs before the request is built.
    assert!(llm.requests().is_empty());

    let messages = channels.list_messages(&channel.id, 50).await.unwrap();
    assert!(messages.iter().any(|message| {
        message.sender == Sender::System && message.content.contains("context is full")
    }));
}

#[tokio::test]
async fn a_single_conversation_without_a_window_is_not_blocked() {
    // A caller that cannot tell us the window (the CLI, the server without
    // COWBOT_SERVER_LLM_CONTEXT_WINDOW) must not be guessed at: the check is
    // skipped and the turn runs, matching the group capacity gate.
    let (store, agent, service, channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;

    let llm = Arc::new(RecordingLlm::new());
    let message = post_user(&channels, &channel, "one more question").await;
    let report = service
        .reply(
            &channel.id,
            &message,
            llm.clone(),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    // A single-participant turn reports its addressee in `agents`, not in
    // `replied` (which the group path fills).
    assert_eq!(report.agents, vec![agent.id.clone()]);
    assert!(report.skipped.is_empty());
    assert_eq!(llm.requests().len(), 1);
}

#[tokio::test]
async fn compaction_summarizes_old_entries_and_keeps_recent_ones() {
    let (store, agent, service, channels, channel) = setup().await;
    for index in 0..6 {
        let role = if index % 2 == 0 {
            ContextRole::User
        } else {
            ContextRole::Assistant
        };
        let mut entry = ContextEntry::new(
            channel.id.clone(),
            agent.id.clone(),
            role,
            format!("turn {index} {}", "x".repeat(4_000)),
        );
        entry.recount();
        store.append_context_entry(&entry).await.unwrap();
    }

    let before = service.context(&channel.id).await.unwrap();
    assert_eq!(before.projection.active_entries, 6);

    let llm = Arc::new(RecordingLlm::new());
    let outcome = service
        .compact(&channel.id, llm.clone(), "recording-model")
        .await
        .unwrap();
    assert!(outcome.compacted);
    assert!(outcome.summarized_entries >= 3);
    assert!(outcome.tokens_after < outcome.tokens_before);

    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    let summaries = entries
        .iter()
        .filter(|entry| entry.kind == cowbot_core::conversation::ContextEntryKind::Summary)
        .count();
    assert_eq!(summaries, 1);
    let excluded = entries.iter().filter(|entry| entry.excluded).count();
    assert_eq!(excluded, outcome.summarized_entries as usize);

    let events = store
        .list_context_events(&channel.id, &agent.id, 10)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, ContextEventKind::Compact);
    assert!(events[0].detail.is_some());

    let messages = channels.list_messages(&channel.id, 50).await.unwrap();
    assert!(messages
        .iter()
        .any(|message| message.sender == Sender::System
            && message.content.contains("Context compacted")));

    // A second compaction has nothing to do while the tail fits the budget.
    let again = service
        .compact(&channel.id, llm, "recording-model")
        .await
        .unwrap();
    assert!(!again.compacted);
}

#[tokio::test]
async fn compaction_keeps_entries_appended_during_the_summary_call() {
    let (store, agent, service, _channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;

    let before = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    let active = before
        .iter()
        .filter(|entry| !entry.excluded)
        .cloned()
        .collect::<Vec<_>>();
    let cutoff = active[service_split(&active)].seq;

    let llm = Arc::new(GatedLlm::new());
    let task = {
        let service = service.clone();
        let channel_id = channel.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move { service.compact(&channel_id, llm, "recording-model").await })
    };

    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the summarizer should be requested");

    let mut appended = ContextEntry::new(
        channel.id.clone(),
        agent.id.clone(),
        ContextRole::User,
        "appended while the summary was running",
    );
    appended.recount();
    let appended_seq = store.append_context_entry(&appended).await.unwrap();

    llm.release.notify_one();
    let outcome = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("compaction should finish")
        .unwrap()
        .unwrap();
    assert!(outcome.compacted);
    assert_eq!(llm.summarizer_calls(), 1);

    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    let summary = entries
        .iter()
        .find(|entry| entry.kind == ContextEntryKind::Summary)
        .expect("one summary");
    assert_eq!(summary.seq, cutoff);
    let appended = entries
        .iter()
        .find(|entry| entry.id == appended.id)
        .expect("the appended entry stays");
    assert_eq!(appended.seq, appended_seq + 1);
    assert!(appended.seq > summary.seq);

    let active_tokens: u32 = entries
        .iter()
        .filter(|entry| !entry.excluded)
        .map(|entry| entry.tokens)
        .sum();
    assert_eq!(outcome.tokens_after, active_tokens);
    assert!(outcome.tokens_before > outcome.tokens_after);
}

#[tokio::test]
async fn concurrent_compactions_on_one_branch_return_in_progress() {
    let (store, agent, service, _channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;

    let llm = Arc::new(GatedLlm::new());
    let first = {
        let service = service.clone();
        let channel_id = channel.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move { service.compact(&channel_id, llm, "recording-model").await })
    };
    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the first summarizer should be requested");

    let second = service
        .compact(&channel.id, llm.clone(), "recording-model")
        .await
        .unwrap();
    assert!(!second.compacted);
    assert!(second.in_progress);
    assert!(second.reason.is_some());

    llm.release.notify_one();
    let first = tokio::time::timeout(Duration::from_secs(5), first)
        .await
        .expect("the first compaction should finish")
        .unwrap()
        .unwrap();
    assert!(first.compacted);
    assert_eq!(llm.summarizer_calls(), 1);

    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.kind == ContextEntryKind::Summary)
            .count(),
        1
    );
    assert_eq!(
        store
            .list_context_events(&channel.id, &agent.id, 10)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn compaction_times_out_without_writing() {
    let (store, agent, service, _channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;

    let llm = Arc::new(GatedLlm::new());
    let task = {
        let service = service.clone();
        let channel_id = channel.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move { service.compact(&channel_id, llm, "recording-model").await })
    };
    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the summarizer should be requested");

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(121)).await;
    let outcome = task.await.unwrap().unwrap();
    tokio::time::resume();

    assert!(!outcome.compacted);
    assert!(!outcome.in_progress);
    assert!(outcome
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("timed out")));

    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    assert!(!entries
        .iter()
        .any(|entry| entry.kind == ContextEntryKind::Summary));
}

#[tokio::test]
async fn compaction_rejects_invalid_sequences_before_the_model_call() {
    let (store, agent, service, _channels, channel) = setup().await;
    let mut imported = ContextEntry::new(
        channel.id.clone(),
        agent.id.clone(),
        ContextRole::User,
        "imported with a zero sequence",
    );
    imported.seq = 0;
    store.insert_context_entry(&imported).await.unwrap();

    let llm = Arc::new(RecordingLlm::new());
    let outcome = service
        .compact(&channel.id, llm.clone(), "recording-model")
        .await
        .unwrap();
    assert!(!outcome.compacted);
    assert!(!outcome.in_progress);
    assert!(outcome.invalid_sequences);
    assert!(llm.requests().is_empty());
}

#[tokio::test]
async fn service_instances_sharing_the_registry_serialize_one_branch() {
    let (store, agent, _service, _channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;
    let context = bootstrap_local(&store).await.unwrap();
    let locks = Arc::new(cowbot_service::CompactionLocks::new());
    let first_service = ConversationService::new(
        store.clone(),
        EventBus::default_bus(),
        context.workspace.id.clone(),
    )
    .with_compaction_locks(locks.clone());
    let second_service = ConversationService::new(
        store.clone(),
        EventBus::default_bus(),
        context.workspace.id.clone(),
    )
    .with_compaction_locks(locks);

    let llm = Arc::new(GatedLlm::new());
    let first = {
        let service = first_service.clone();
        let channel_id = channel.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move { service.compact(&channel_id, llm, "recording-model").await })
    };
    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the first summarizer should be requested");

    let second = second_service
        .compact(&channel.id, llm.clone(), "recording-model")
        .await
        .unwrap();
    assert!(!second.compacted);
    assert!(second.in_progress);

    llm.release.notify_one();
    let first = tokio::time::timeout(Duration::from_secs(5), first)
        .await
        .expect("the first compaction should finish")
        .unwrap()
        .unwrap();
    assert!(first.compacted);
    assert_eq!(llm.summarizer_calls(), 1);
}

#[tokio::test]
async fn independent_branches_compact_concurrently() {
    let fixture = group_fixture(None).await;
    for participant in &fixture.participants {
        seed_large_entries(&fixture.store, &fixture.channel, &participant.id, 6).await;
    }

    let llm = Arc::new(BarrierLlm::new());
    let first = {
        let service = fixture.service.clone();
        let channel_id = fixture.channel.id.clone();
        let agent_id = fixture.participants[0].id.clone();
        let llm = llm.clone();
        tokio::spawn(async move {
            service
                .compact_participant(&channel_id, &agent_id, llm, "recording-model")
                .await
        })
    };
    let second = {
        let service = fixture.service.clone();
        let channel_id = fixture.channel.id.clone();
        let agent_id = fixture.participants[1].id.clone();
        let llm = llm.clone();
        tokio::spawn(async move {
            service
                .compact_participant(&channel_id, &agent_id, llm, "recording-model")
                .await
        })
    };

    let (first, second) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(first, second)
    })
    .await
    .expect("both branches should reach the summarizer barrier");
    assert!(first.unwrap().unwrap().compacted);
    assert!(second.unwrap().unwrap().compacted);
    assert_eq!(llm.summarizer_calls(), 2);

    for participant in &fixture.participants {
        let entries = fixture
            .store
            .list_context_entries(&fixture.channel.id, &participant.id)
            .await
            .unwrap();
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.kind == ContextEntryKind::Summary)
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn group_auto_compaction_skips_a_branch_that_is_already_compacting() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].clone();
    seed_large_entries(&fixture.store, &fixture.channel, &planner.id, 6).await;
    let mut settings = fixture.service.settings(&fixture.channel.id).await.unwrap();
    settings.auto_compact = true;
    settings.compact_threshold = 1;
    fixture
        .store
        .update_conversation_settings(&settings)
        .await
        .unwrap();

    let llm = Arc::new(GatedLlm::new());
    let manual = {
        let service = fixture.service.clone();
        let channel_id = fixture.channel.id.clone();
        let agent_id = planner.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move {
            service
                .compact_participant(&channel_id, &agent_id, llm, "recording-model")
                .await
        })
    };
    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the manual summarizer should be requested");

    let message = post_user(&fixture.channels, &fixture.channel, "@Planner status").await;
    let mut turn_options = options();
    turn_options.participant_capacity = vec![
        ParticipantCapacity {
            agent_id: planner.id.clone(),
            usable_window: 60_000,
            tool_tokens: 0,
        },
        ParticipantCapacity {
            agent_id: fixture.participants[1].id.clone(),
            usable_window: 60_000,
            tool_tokens: 0,
        },
    ];
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            llm.clone(),
            ToolRegistry::new(),
            &turn_options,
        )
        .await
        .unwrap();
    assert_eq!(report.replied, vec![planner.id.clone()]);

    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert!(!messages.iter().any(|message| {
        message.sender == Sender::System
            && message
                .content
                .contains("Context compacted automatically for Planner")
    }));

    llm.release.notify_one();
    let outcome = tokio::time::timeout(Duration::from_secs(5), manual)
        .await
        .expect("the manual compaction should finish")
        .unwrap()
        .unwrap();
    assert!(outcome.compacted);
    let entries = fixture
        .store
        .list_context_entries(&fixture.channel.id, &planner.id)
        .await
        .unwrap();
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.kind == ContextEntryKind::Summary)
            .count(),
        1
    );
}

#[tokio::test]
async fn group_auto_compaction_reports_an_in_progress_branch_instead_of_full_advice() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].clone();
    let coder = fixture.participants[1].clone();
    seed_large_entries(&fixture.store, &fixture.channel, &planner.id, 6).await;
    let mut settings = fixture.service.settings(&fixture.channel.id).await.unwrap();
    settings.auto_compact = true;
    settings.compact_threshold = 1;
    fixture
        .store
        .update_conversation_settings(&settings)
        .await
        .unwrap();

    let llm = Arc::new(GatedLlm::new());
    let manual = {
        let service = fixture.service.clone();
        let channel_id = fixture.channel.id.clone();
        let agent_id = planner.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move {
            service
                .compact_participant(&channel_id, &agent_id, llm, "recording-model")
                .await
        })
    };
    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the manual summarizer should be requested");

    let message = post_user(&fixture.channels, &fixture.channel, "@team status update").await;
    let mut turn_options = options();
    turn_options.participant_capacity = vec![ParticipantCapacity {
        agent_id: planner.id.clone(),
        usable_window: 1,
        tool_tokens: 0,
    }];
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            llm.clone(),
            ToolRegistry::new(),
            &turn_options,
        )
        .await
        .unwrap();
    assert_eq!(report.skipped, vec![planner.id.clone()]);
    assert_eq!(report.replied, vec![coder.id.clone()]);

    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert!(messages.iter().any(|message| {
        message.sender == Sender::System
            && message.content.contains("being compacted")
            && !message.content.contains("context is full")
    }));

    llm.release.notify_one();
    let outcome = tokio::time::timeout(Duration::from_secs(5), manual)
        .await
        .expect("the manual compaction should finish")
        .unwrap()
        .unwrap();
    assert!(outcome.compacted);
}

#[tokio::test]
async fn clearing_context_during_compaction_writes_nothing() {
    let (store, agent, service, channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;

    let llm = Arc::new(GatedLlm::new());
    let task = {
        let service = service.clone();
        let channel_id = channel.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move { service.compact(&channel_id, llm, "recording-model").await })
    };
    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the summarizer should be requested");

    let cleared = service.clear_context(&channel.id).await.unwrap();
    assert!(cleared >= 6);
    llm.release.notify_one();

    let outcome = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("compaction should finish")
        .unwrap()
        .unwrap();
    assert!(!outcome.compacted);
    assert!(outcome.reason.is_some());

    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    assert!(!entries
        .iter()
        .any(|entry| entry.kind == ContextEntryKind::Summary));
    let messages = channels.list_messages(&channel.id, 50).await.unwrap();
    assert!(!messages
        .iter()
        .any(|message| message.content.contains("Context compacted:")));
}

#[tokio::test]
async fn compaction_reports_a_stale_prefix_when_an_entry_is_excluded_during_the_call() {
    let (store, agent, service, _channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;

    let llm = Arc::new(GatedLlm::new());
    let task = {
        let service = service.clone();
        let channel_id = channel.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move { service.compact(&channel_id, llm, "recording-model").await })
    };
    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the summarizer should be requested");

    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    let active = entries
        .iter()
        .filter(|entry| !entry.excluded)
        .cloned()
        .collect::<Vec<_>>();
    let summarized = &active[..service_split(&active)];
    store
        .exclude_context_entries(std::slice::from_ref(&summarized[0].id))
        .await
        .unwrap();

    llm.release.notify_one();
    let outcome = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("compaction should finish")
        .unwrap()
        .unwrap();
    assert!(!outcome.compacted);
    assert!(!outcome.in_progress);
    assert!(outcome
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("changed")));

    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    assert!(!entries
        .iter()
        .any(|entry| entry.kind == ContextEntryKind::Summary));
}

#[tokio::test]
async fn clearing_one_participant_during_compaction_writes_nothing() {
    let (store, agent, service, _channels, channel) = setup().await;
    seed_large_entries(&store, &channel, &agent.id, 6).await;

    let llm = Arc::new(GatedLlm::new());
    let task = {
        let service = service.clone();
        let channel_id = channel.id.clone();
        let llm = llm.clone();
        tokio::spawn(async move { service.compact(&channel_id, llm, "recording-model").await })
    };
    tokio::time::timeout(Duration::from_secs(5), llm.entered.notified())
        .await
        .expect("the summarizer should be requested");

    let cleared = service
        .clear_participant_context(&channel.id, &agent.id)
        .await
        .unwrap();
    assert!(cleared >= 6);
    llm.release.notify_one();

    let outcome = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("compaction should finish")
        .unwrap()
        .unwrap();
    assert!(!outcome.compacted);
    assert!(outcome.reason.is_some());

    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    assert!(!entries
        .iter()
        .any(|entry| entry.kind == ContextEntryKind::Summary));
}

#[tokio::test]
async fn clearing_context_excludes_entries_without_deleting_messages() {
    let (store, agent, service, channels, channel) = setup().await;
    let llm = Arc::new(RecordingLlm::new());
    let message = channels
        .post_message(
            &channel.id,
            Sender::User("user-1".to_string()),
            "remember this",
        )
        .await
        .unwrap();
    service
        .reply(&channel.id, &message, llm, ToolRegistry::new(), &options())
        .await
        .unwrap();

    let cleared = service.clear_context(&channel.id).await.unwrap();
    assert!(cleared >= 2);
    let entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    assert!(entries.iter().all(|entry| entry.excluded));

    let messages = channels.list_messages(&channel.id, 50).await.unwrap();
    assert!(messages
        .iter()
        .any(|message| message.content == "remember this"));
    assert!(messages
        .iter()
        .any(|message| message.content.contains("Context cleared")));

    let context = service.context(&channel.id).await.unwrap();
    assert_eq!(context.projection.active_entries, 0);
    assert!(context.projection.excluded_entries >= 2);
}

#[tokio::test]
async fn direct_and_group_channels_keep_their_kind_and_behavior() {
    let (store, agent, service, channels, _) = setup().await;
    let direct = channels
        .ensure_agent_channel(
            &store.list_workspaces().await.unwrap().first().unwrap().id,
            &agent,
        )
        .await
        .unwrap();
    assert!(direct.is_direct());
    assert_eq!(direct.agent_id.as_ref(), Some(&agent.id));

    let group = channels
        .create_channel(
            &store.list_workspaces().await.unwrap().first().unwrap().id,
            "general",
            "General",
        )
        .await
        .unwrap();
    assert_eq!(group.kind, cowbot_core::conversation::ChannelKind::Channel);

    // Conversation-only operations reject other channel kinds.
    assert!(service.context(&direct.id).await.is_err());
    assert!(service.context(&group.id).await.is_err());
}

