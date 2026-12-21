

struct RecordingLlm {
    requests: Mutex<Vec<ChatCompletionRequest>>,
    answer: Mutex<u32>,
}

impl RecordingLlm {
    fn new() -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            answer: Mutex::new(0),
        }
    }

    fn requests(&self) -> Vec<ChatCompletionRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl LlmProvider for RecordingLlm {
    fn name(&self) -> &str {
        "recording"
    }

    async fn chat_complete(
        &self,
        request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        self.requests.lock().unwrap().push(request.clone());
        let mut answer = self.answer.lock().unwrap();
        *answer += 1;
        let summarizing = request
            .messages
            .first()
            .map(|message| {
                message
                    .content
                    .starts_with("You compress conversation history")
            })
            .unwrap_or(false);
        let content = if summarizing {
            "summary text".to_string()
        } else {
            format!("answer {answer}")
        };
        Ok(ChatCompletionResponse {
            content: Some(content),
            tool_calls: Vec::new(),
            finish_reason: Some("stop".to_string()),
            usage: Some(TokenUsage {
                uncached_input_tokens: 20,
                cached_input_tokens: 80,
                output_tokens: 10,
                ..TokenUsage::default()
            }),
            raw_usage: None,
        })
    }
}

fn test_response(content: String) -> ChatCompletionResponse {
    ChatCompletionResponse {
        content: Some(content),
        tool_calls: Vec::new(),
        finish_reason: Some("stop".to_string()),
        usage: Some(TokenUsage {
            uncached_input_tokens: 20,
            cached_input_tokens: 80,
            output_tokens: 10,
            ..TokenUsage::default()
        }),
        raw_usage: None,
    }
}

fn is_summarizer_request(request: &ChatCompletionRequest) -> bool {
    request
        .messages
        .first()
        .map(|message| {
            message
                .content
                .starts_with("You compress conversation history")
        })
        .unwrap_or(false)
}

/// Blocks the summarizing request until the test releases it.
struct GatedLlm {
    entered: Notify,
    release: Notify,
    summarizer_calls: Mutex<usize>,
    answers: Mutex<u32>,
}

impl GatedLlm {
    fn new() -> Self {
        Self {
            entered: Notify::new(),
            release: Notify::new(),
            summarizer_calls: Mutex::new(0),
            answers: Mutex::new(0),
        }
    }

    fn summarizer_calls(&self) -> usize {
        *self.summarizer_calls.lock().unwrap()
    }
}

#[async_trait]
impl LlmProvider for GatedLlm {
    fn name(&self) -> &str {
        "gated"
    }

    async fn chat_complete(
        &self,
        request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        if is_summarizer_request(request) {
            *self.summarizer_calls.lock().unwrap() += 1;
            self.entered.notify_one();
            self.release.notified().await;
            return Ok(test_response("summary text".to_string()));
        }
        let mut answers = self.answers.lock().unwrap();
        *answers += 1;
        Ok(test_response(format!("answer {answers}")))
    }
}

/// Requires two summarizer calls to enter before either returns.
struct BarrierLlm {
    barrier: Barrier,
    summarizer_calls: Mutex<usize>,
}

impl BarrierLlm {
    fn new() -> Self {
        Self {
            barrier: Barrier::new(2),
            summarizer_calls: Mutex::new(0),
        }
    }

    fn summarizer_calls(&self) -> usize {
        *self.summarizer_calls.lock().unwrap()
    }
}

#[async_trait]
impl LlmProvider for BarrierLlm {
    fn name(&self) -> &str {
        "barrier"
    }

    async fn chat_complete(
        &self,
        request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        if is_summarizer_request(request) {
            *self.summarizer_calls.lock().unwrap() += 1;
            self.barrier.wait().await;
            return Ok(test_response("summary text".to_string()));
        }
        Ok(test_response("answer".to_string()))
    }
}

async fn setup() -> (
    Store,
    AgentProfile,
    ConversationService,
    ChannelService,
    Channel,
) {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let context = bootstrap_local(&store).await.unwrap();
    let agent = StandardRoles::coder();
    store
        .upsert_agent(&context.workspace.id, &agent)
        .await
        .unwrap();

    let bus = EventBus::default_bus();
    let service =
        ConversationService::new(store.clone(), bus.clone(), context.workspace.id.clone());
    let channels = ChannelService::new(store.clone(), bus);
    let channel = service
        .create(
            Some("Design review"),
            &agent.id,
            Some("provider-1".to_string()),
            "recording-model",
        )
        .await
        .unwrap();
    (store, agent, service, channels, channel)
}

fn options() -> ChannelTurnOptions {
    ChannelTurnOptions {
        approval_level: ApprovalLevel::Trusted,
        max_concurrency: 2,
        use_model_permissions: false,
        approval_timeout: None,
        platform_context: None,
        where_from: Default::default(),
        participant_capacity: Vec::new(),
    }
}

fn user_message(channel: &Channel, content: &str) -> ChannelMessage {
    ChannelMessage::new(
        channel.id.clone(),
        Sender::User("user-1".to_string()),
        content,
    )
}

struct GroupFixture {
    store: Store,
    service: ConversationService,
    channels: ChannelService,
    participants: Vec<AgentProfile>,
    channel: Channel,
}

async fn group_fixture(default_responder: Option<AgentId>) -> GroupFixture {
    let participants = vec![
        AgentProfile::new("Planner", "Architect", "Plan", "Careful"),
        AgentProfile::new("Coder", "Engineer", "Ship", "Careful"),
    ];
    group_fixture_with(participants, default_responder).await
}

async fn group_fixture_with(
    participants: Vec<AgentProfile>,
    default_responder: Option<AgentId>,
) -> GroupFixture {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let context = bootstrap_local(&store).await.unwrap();
    for agent in &participants {
        store
            .upsert_agent(&context.workspace.id, agent)
            .await
            .unwrap();
    }
    let bus = EventBus::default_bus();
    let service =
        ConversationService::new(store.clone(), bus.clone(), context.workspace.id.clone());
    let channels = ChannelService::new(store.clone(), bus);
    let ids = participants
        .iter()
        .map(|agent| agent.id.clone())
        .collect::<Vec<_>>();
    let channel = service
        .create_group(
            Some("Build crew"),
            &ids,
            Some("provider-1".to_string()),
            "recording-model",
            default_responder,
        )
        .await
        .unwrap();
    GroupFixture {
        store,
        service,
        channels,
        participants,
        channel,
    }
}

async fn post_user(channels: &ChannelService, channel: &Channel, content: &str) -> ChannelMessage {
    channels
        .post_message(&channel.id, Sender::User("user-1".to_string()), content)
        .await
        .unwrap()
}

