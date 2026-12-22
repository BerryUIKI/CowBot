#[tokio::test]
async fn group_creation_validates_participants_and_default_responder() {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let context = bootstrap_local(&store).await.unwrap();
    let planner = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
    let coder = AgentProfile::new("Coder", "Engineer", "Ship", "Careful");
    for agent in [&planner, &coder] {
        store
            .upsert_agent(&context.workspace.id, agent)
            .await
            .unwrap();
    }
    let bus = EventBus::default_bus();
    let service = ConversationService::new(store.clone(), bus, context.workspace.id.clone());

    assert!(service
        .create_group(
            None,
            std::slice::from_ref(&planner.id),
            None,
            "mock-model",
            None
        )
        .await
        .is_err());
    assert!(service
        .create_group(
            None,
            &[planner.id.clone(), planner.id.clone()],
            None,
            "mock-model",
            None
        )
        .await
        .is_err());
    assert!(service
        .create_group(
            None,
            &[planner.id.clone(), coder.id.clone()],
            None,
            "mock-model",
            Some(AgentId::new("missing-agent"))
        )
        .await
        .is_err());
    let too_many = vec![planner.id.clone(); 9];
    assert!(service
        .create_group(None, &too_many, None, "mock-model", None)
        .await
        .is_err());

    let channel = service
        .create_group(
            Some("Valid crew"),
            &[planner.id.clone(), coder.id.clone()],
            Some("provider-1".to_string()),
            "mock-model",
            Some(coder.id.clone()),
        )
        .await
        .unwrap();
    let settings = service.settings(&channel.id).await.unwrap();
    assert_eq!(settings.mode, ConversationMode::Group);
    assert_eq!(settings.default_responder.as_ref(), Some(&coder.id));
    let stored = store.list_channel_participants(&channel.id).await.unwrap();
    assert_eq!(
        stored
            .iter()
            .map(|participant| participant.position)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
}

#[tokio::test]
async fn group_mention_routes_only_to_the_named_participant() {
    let fixture = group_fixture(None).await;
    let message = post_user(
        &fixture.channels,
        &fixture.channel,
        "@Coder plan the release",
    )
    .await;

    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    let coder = fixture.participants[1].id.clone();
    assert_eq!(report.agents, vec![coder.clone()]);
    assert_eq!(report.tasks.len(), 1);
    assert_eq!(report.replied, vec![coder.clone()]);
    assert!(report.unknown_mentions.is_empty());

    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert_eq!(agent_replies(&messages), vec![coder.clone()]);

    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Mention);
    assert_eq!(turn.selected_agents, vec![coder.clone()]);
    assert_eq!(turn.task_ids, report.tasks);
    assert!(turn.mirrored_at.is_some());

    // The user message enters every branch; only the responder gets an answer.
    for agent in &fixture.participants {
        let entries = fixture
            .store
            .list_context_entries(&fixture.channel.id, &agent.id)
            .await
            .unwrap();
        assert!(entries.iter().any(|entry| {
            entry.role == ContextRole::User
                && entry.content == "@Coder plan the release"
                && entry.author_agent_id.is_none()
        }));
    }
    let planner_entries = fixture
        .store
        .list_context_entries(&fixture.channel.id, &fixture.participants[0].id)
        .await
        .unwrap();
    assert!(!planner_entries
        .iter()
        .any(|entry| entry.role == ContextRole::Assistant));
}

#[tokio::test]
async fn group_broadcast_routes_to_every_participant_and_mirrors_peer_replies() {
    let fixture = group_fixture(None).await;
    let message = post_user(&fixture.channels, &fixture.channel, "@team status update").await;

    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.agents.len(), 2);
    assert_eq!(report.tasks.len(), 2);
    assert_eq!(report.replied.len(), 2);
    assert!(report.failed.is_empty());
    assert!(report.skipped.is_empty());

    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    let replied = agent_replies(&messages);
    assert_eq!(replied.len(), 2);

    // Each branch keeps the other participant's settled reply as authored
    // teammate history, never as the user's words.
    for (index, agent) in fixture.participants.iter().enumerate() {
        let other = &fixture.participants[1 - index];
        let entries = fixture
            .store
            .list_context_entries(&fixture.channel.id, &agent.id)
            .await
            .unwrap();
        let mirrored = entries
            .iter()
            .find(|entry| entry.author_agent_id.as_ref() == Some(&other.id))
            .expect("peer reply is mirrored into every other branch");
        assert_eq!(mirrored.role, ContextRole::User);
        assert!(mirrored.content.starts_with(&format!("[{}]", other.name)));
    }
}

#[tokio::test]
async fn group_unknown_mentions_are_reported_without_a_reply() {
    let fixture = group_fixture(None).await;
    let message = post_user(&fixture.channels, &fixture.channel, "@Ghost are you there?").await;

    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    assert!(report.agents.is_empty());
    assert!(report.tasks.is_empty());
    assert_eq!(report.unknown_mentions, vec!["Ghost".to_string()]);

    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert!(agent_replies(&messages).is_empty());
    assert!(messages.iter().any(|message| {
        message.sender == Sender::System
            && message.content.contains("@Ghost")
            && message.content.contains("@Planner")
    }));

    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Unmatched);
    assert!(turn.selected_agents.is_empty());
    assert_eq!(turn.unknown_mentions, vec!["Ghost".to_string()]);
}

#[tokio::test]
async fn group_mixed_mentions_answer_and_report_the_unknown_names() {
    let fixture = group_fixture(None).await;
    let message = post_user(&fixture.channels, &fixture.channel, "@Coder @Ghost ship it").await;

    let llm = RecordingLlm::new();
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(llm),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.agents, vec![fixture.participants[1].id.clone()]);
    assert_eq!(report.unknown_mentions, vec!["Ghost".to_string()]);
    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert_eq!(
        agent_replies(&messages),
        vec![fixture.participants[1].id.clone()]
    );
    assert!(messages
        .iter()
        .any(|message| message.sender == Sender::System && message.content.contains("@Ghost")));
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Mention);
    assert_eq!(turn.unknown_mentions, vec!["Ghost".to_string()]);
}

#[tokio::test]
async fn group_without_a_mention_or_default_responder_is_silent() {
    let fixture = group_fixture(None).await;
    let message = post_user(&fixture.channels, &fixture.channel, "status update").await;

    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    assert!(report.agents.is_empty());
    assert!(report.tasks.is_empty());
    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert_eq!(messages.len(), 1, "a silent turn posts no notice");
    assert!(agent_replies(&messages).is_empty());

    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Silent);
    assert!(turn.task_ids.is_empty());
}

#[tokio::test]
async fn conversation_model_scope_follows_or_pins_through_update() {
    let (_store, _agent, service, _channels, channel) = setup().await;
    let settings = service.settings(&channel.id).await.unwrap();
    assert!(settings.model_follows_default);

    let pinned = service
        .update_settings(
            &channel.id,
            &ConversationSettingsUpdate {
                provider_id: Some("provider-2".to_string()),
                model: Some("qwen-plus".to_string()),
                model_follows_default: Some(false),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();
    assert!(!pinned.model_follows_default);
    assert_eq!(pinned.provider_id.as_deref(), Some("provider-2"));
    assert_eq!(pinned.model, "qwen-plus");

    let following = service
        .update_settings(
            &channel.id,
            &ConversationSettingsUpdate {
                provider_id: Some(String::new()),
                model: Some("deepseek-chat".to_string()),
                model_follows_default: Some(true),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();
    assert!(following.model_follows_default);
    assert_eq!(following.provider_id, None);
    assert_eq!(following.model, "deepseek-chat");

    let rejected = service
        .update_settings(
            &channel.id,
            &ConversationSettingsUpdate {
                model: Some("   ".to_string()),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await;
    assert!(matches!(rejected, Err(CowError::Config(_))));
}

#[tokio::test]
async fn group_default_responder_answers_an_unaddressed_message() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].id.clone();
    fixture
        .service
        .update_settings(
            &fixture.channel.id,
            &ConversationSettingsUpdate {
                auto_compact: None,
                compact_threshold: None,
                router_enabled: None,
                default_responder: Some(planner.clone()),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();

    let message = post_user(&fixture.channels, &fixture.channel, "status update").await;
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.agents, vec![planner.clone()]);
    assert_eq!(report.replied, vec![planner.clone()]);
    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert_eq!(agent_replies(&messages), vec![planner.clone()]);
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Default);
    let task = fixture
        .store
        .get_task(&turn.task_ids[0])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        task.source,
        TaskSource::ConversationTurn,
        "group turns are hidden from the task list like single turns"
    );
}

/// A provider whose answer is a fixed string, so cleanup can be observed.
struct FixedLlm {
    answer: String,
}

#[async_trait]
impl LlmProvider for FixedLlm {
    fn name(&self) -> &str {
        "fixed"
    }

    async fn chat_complete(
        &self,
        _request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        Ok(ChatCompletionResponse {
            content: Some(self.answer.clone()),
            tool_calls: Vec::new(),
            finish_reason: Some("stop".to_string()),
            usage: None,
            raw_usage: None,
        })
    }

    async fn list_models(&self) -> CowResult<Vec<cowbot_llm::DiscoveredModel>> {
        Ok(vec![cowbot_llm::DiscoveredModel {
            id: "fixed-model".to_string(),
            context_window: None,
            max_output_tokens: None,
        }])
    }
}

#[tokio::test]
async fn rotation_picks_the_next_participant_after_the_last_speaker() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].id.clone();
    let coder = fixture.participants[1].id.clone();
    fixture
        .service
        .update_settings(
            &fixture.channel.id,
            &ConversationSettingsUpdate {
                routing_mode: Some(cowbot_core::conversation::RoutingMode::Rotation),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();

    // No speaker yet: the first participant opens the rotation.
    let first = post_user(&fixture.channels, &fixture.channel, "who starts?").await;
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &first,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    assert_eq!(report.replied, vec![planner.clone()]);
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &first.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Rotation);

    // The next turn goes to the following participant, with no router call.
    let second = post_user(&fixture.channels, &fixture.channel, "and now?").await;
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &second,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    assert_eq!(report.replied, vec![coder.clone()]);

    // A mention still wins over the rotation.
    let third = post_user(&fixture.channels, &fixture.channel, "@Planner ping").await;
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &third,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    assert_eq!(report.replied, vec![planner.clone()]);
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &third.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Mention);
}

#[tokio::test]
async fn a_muted_participant_is_skipped_but_stays_in_the_roster() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].id.clone();
    let coder = fixture.participants[1].id.clone();
    fixture
        .service
        .update_settings(
            &fixture.channel.id,
            &ConversationSettingsUpdate {
                routing_mode: Some(cowbot_core::conversation::RoutingMode::Rotation),
                muted_participants: Some(vec![planner.clone()]),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();

    let message = post_user(&fixture.channels, &fixture.channel, "go").await;
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    assert_eq!(
        report.replied,
        vec![coder.clone()],
        "the muted agent was skipped"
    );

    // The roster is unchanged: muting is not removal.
    let roster = fixture
        .store
        .list_channel_participants(&fixture.channel.id)
        .await
        .unwrap();
    assert_eq!(roster.len(), 2);

    // Muting everyone leaves the turn silent rather than failing.
    fixture
        .service
        .update_settings(
            &fixture.channel.id,
            &ConversationSettingsUpdate {
                muted_participants: Some(vec![planner, coder]),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();
    let message = post_user(&fixture.channels, &fixture.channel, "anyone?").await;
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    assert!(report.replied.is_empty());
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Silent);
}

#[tokio::test]
async fn a_mute_outside_the_roster_is_refused() {
    let fixture = group_fixture(None).await;
    let stranger = AgentId::new("stranger");
    let error = fixture
        .service
        .update_settings(
            &fixture.channel.id,
            &ConversationSettingsUpdate {
                muted_participants: Some(vec![stranger]),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("not a participant"),
        "got {error}"
    );
}

#[tokio::test]
async fn a_group_reply_is_cleaned_of_a_speaker_label_and_cross_talk() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].id.clone();
    fixture
        .service
        .update_settings(
            &fixture.channel.id,
            &ConversationSettingsUpdate {
                default_responder: Some(planner),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();

    let utterance = "Planner: The plan is ready.\nCoder: I will build it.";
    let message = post_user(&fixture.channels, &fixture.channel, "report").await;
    fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(FixedLlm {
                answer: utterance.to_string(),
            }),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    let reply = messages
        .iter()
        .find(|message| matches!(message.sender, Sender::Agent(_)))
        .expect("an agent reply");
    assert_eq!(
        reply.content, "The plan is ready.",
        "the speaker label is stripped and the other speaker's line is cut"
    );

    // Turning cleanup off keeps the raw output.
    fixture
        .service
        .update_settings(
            &fixture.channel.id,
            &ConversationSettingsUpdate {
                reply_cleanup: Some(false),
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();
    let message = post_user(&fixture.channels, &fixture.channel, "again").await;
    fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(FixedLlm {
                answer: utterance.to_string(),
            }),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    let replies: Vec<&ChannelMessage> = messages
        .iter()
        .filter(|message| matches!(message.sender, Sender::Agent(_)))
        .collect();
    assert!(replies[1].content.contains("Coder: I will build it."));
}

#[tokio::test]
async fn stale_default_responder_falls_back_to_main_with_a_notice() {
    let main = AgentProfile::new("main", "Primary Assistant", "Coordinate", "Careful");
    let planner = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
    let coder = AgentProfile::new("Coder", "Engineer", "Ship", "Careful");
    let participants = vec![planner, coder, main.clone()];
    let fixture = group_fixture_with(participants, None).await;

    let mut settings = fixture.service.settings(&fixture.channel.id).await.unwrap();
    settings.default_responder = Some(AgentId::new("missing-agent"));
    fixture
        .store
        .update_conversation_settings(&settings)
        .await
        .unwrap();

    let message = post_user(&fixture.channels, &fixture.channel, "status update").await;
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.agents, vec![main.id.clone()]);
    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert!(messages.iter().any(|message| {
        message.sender == Sender::System
            && message.content.contains("no longer a participant")
            && message.content.contains("main")
    }));
}

#[tokio::test]
async fn group_capacity_skips_a_full_branch_and_answers_with_the_others() {
    let fixture = group_fixture(None).await;
    let message = post_user(&fixture.channels, &fixture.channel, "@team status update").await;
    let planner = fixture.participants[0].id.clone();
    let coder = fixture.participants[1].id.clone();

    let mut turn_options = options();
    turn_options.participant_capacity = vec![ParticipantCapacity {
        agent_id: planner.clone(),
        usable_window: 1,
        tool_tokens: 0,
    }];
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &turn_options,
        )
        .await
        .unwrap();

    assert_eq!(report.skipped, vec![planner.clone()]);
    assert_eq!(report.agents, vec![coder.clone()]);
    assert_eq!(report.replied, vec![coder.clone()]);
    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert!(messages.iter().any(|message| {
        message.sender == Sender::System && message.content.contains("Planner was skipped")
    }));
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.selected_agents, vec![coder]);
}

#[tokio::test]
async fn group_per_participant_context_and_clear() {
    let fixture = group_fixture(None).await;
    let message = post_user(&fixture.channels, &fixture.channel, "@team status update").await;
    fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(RecordingLlm::new()),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    let context = fixture.service.context(&fixture.channel.id).await.unwrap();
    assert_eq!(context.participants.len(), 2);
    assert_eq!(context.agent_id, fixture.participants[0].id);
    assert_eq!(context.participants[0].agent_name, "Planner");
    assert_eq!(context.participants[1].agent_id, fixture.participants[1].id);
    assert!(context.participants[0].projection.active_entries > 0);
    assert!(context.participants[1].projection.active_entries > 0);
    assert!(context.participants[0].cache_last_run.calls > 0);

    let coder = fixture.participants[1].id.clone();
    let cleared = fixture
        .service
        .clear_participant_context(&fixture.channel.id, &coder)
        .await
        .unwrap();
    assert!(cleared > 0);

    let coder_entries = fixture
        .store
        .list_context_entries(&fixture.channel.id, &coder)
        .await
        .unwrap();
    assert!(coder_entries.iter().all(|entry| entry.excluded));
    let planner_entries = fixture
        .store
        .list_context_entries(&fixture.channel.id, &fixture.participants[0].id)
        .await
        .unwrap();
    assert!(planner_entries.iter().any(|entry| !entry.excluded));

    let context = fixture.service.context(&fixture.channel.id).await.unwrap();
    assert_eq!(context.participants[1].projection.active_entries, 0);
    assert!(context.participants[0].projection.active_entries > 0);
}

#[tokio::test]
async fn group_auto_compacts_a_branch_before_answering() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].clone();
    for index in 0..6 {
        let role = if index % 2 == 0 {
            ContextRole::User
        } else {
            ContextRole::Assistant
        };
        let mut entry = ContextEntry::new(
            fixture.channel.id.clone(),
            planner.id.clone(),
            role,
            format!("turn {index} {}", "x".repeat(4_000)),
        );
        entry.recount();
        fixture.store.append_context_entry(&entry).await.unwrap();
    }
    let mut settings = fixture.service.settings(&fixture.channel.id).await.unwrap();
    settings.auto_compact = true;
    settings.compact_threshold = 1;
    fixture
        .store
        .update_conversation_settings(&settings)
        .await
        .unwrap();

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
            Arc::new(RecordingLlm::new()),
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
    assert!(messages.iter().any(|message| {
        message.sender == Sender::System
            && message
                .content
                .contains("Context compacted automatically for Planner")
    }));
    let entries = fixture
        .store
        .list_context_entries(&fixture.channel.id, &planner.id)
        .await
        .unwrap();
    assert!(entries
        .iter()
        .any(|entry| entry.kind == ContextEntryKind::Summary));
}

#[tokio::test]
async fn group_partial_failure_keeps_the_other_answers() {
    let participants = vec![
        AgentProfile::new("Planner", "Architect", "Plan", "Careful"),
        AgentProfile::new("Coder", "Engineer", "Ship", "fails-on-request-marker"),
    ];
    let fixture = group_fixture_with(participants, None).await;
    let planner = fixture.participants[0].id.clone();
    let coder = fixture.participants[1].id.clone();
    let message = post_user(&fixture.channels, &fixture.channel, "@team status update").await;

    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            Arc::new(FailingLlm {
                fail_on: "fails-on-request-marker".to_string(),
            }),
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.replied, vec![planner.clone()]);
    assert_eq!(report.failed, vec![coder.clone()]);
    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert_eq!(agent_replies(&messages), vec![planner]);
    assert!(messages.iter().any(|message| {
        message.sender == Sender::System && message.content.contains("Coder could not answer")
    }));
}

async fn enable_router(fixture: &GroupFixture, default_responder: Option<AgentId>) {
    fixture
        .service
        .update_settings(
            &fixture.channel.id,
            &ConversationSettingsUpdate {
                auto_compact: None,
                compact_threshold: None,
                router_enabled: Some(true),
                default_responder,
                ..ConversationSettingsUpdate::default()
            },
        )
        .await
        .unwrap();
}

async fn run_routed_turn(
    fixture: &GroupFixture,
    llm: Arc<RouterLlm>,
    content: &str,
) -> (ChannelMessage, cowbot_service::ChannelTurnReport) {
    let message = post_user(&fixture.channels, &fixture.channel, content).await;
    let report = fixture
        .service
        .reply(
            &fixture.channel.id,
            &message,
            llm,
            ToolRegistry::new(),
            &options(),
        )
        .await
        .unwrap();
    (message, report)
}

#[tokio::test]
async fn router_selects_participants_and_records_usage() {
    let fixture = group_fixture(None).await;
    enable_router(&fixture, None).await;
    let coder = fixture.participants[1].id.clone();
    let llm = Arc::new(RouterLlm::new(RouterReply::Json(
        r#"{"agents":["Coder"],"reason":"implementation work"}"#,
    )));

    let (message, report) = run_routed_turn(&fixture, llm.clone(), "who should take this?").await;

    assert_eq!(report.agents, vec![coder.clone()]);
    assert_eq!(report.replied, vec![coder.clone()]);
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Router);
    assert_eq!(turn.selected_agents, vec![coder.clone()]);
    assert_eq!(turn.reason.as_deref(), Some("implementation work"));
    assert!(turn.router_call_id.is_some());

    let requests = llm.router_requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.temperature, Some(0.0));
    assert!(request.tools.is_empty());
    let prompt = &request.messages[1].content;
    assert!(prompt.contains("- Planner — Architect: Plan"));
    assert!(prompt.contains("- Coder — Engineer: Ship"));
    assert!(prompt.contains("Latest message from the user:\nwho should take this?"));

    // Router usage is billed to the channel but never to the agent's run.
    let total = fixture
        .store
        .sum_llm_usage_for_channel(&fixture.channel.id)
        .await
        .unwrap();
    assert_eq!(total.calls, 2);
    let coder_usage = fixture
        .store
        .latest_run_usage_for_channel_agent(&fixture.channel.id, &coder)
        .await
        .unwrap();
    assert_eq!(coder_usage.calls, 1);
}

#[tokio::test]
async fn router_accepts_a_single_agent_name_case_insensitively() {
    let fixture = group_fixture(None).await;
    enable_router(&fixture, None).await;
    let coder = fixture.participants[1].id.clone();
    let llm = Arc::new(RouterLlm::new(RouterReply::Json(
        r#"{"agent":"coder","reason":"coding task"}"#,
    )));

    let (message, report) = run_routed_turn(&fixture, llm, "who should take this?").await;

    assert_eq!(report.agents, vec![coder.clone()]);
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Router);
    assert_eq!(turn.selected_agents, vec![coder]);
    assert_eq!(turn.reason.as_deref(), Some("coding task"));
}

#[tokio::test]
async fn explicit_mentions_skip_the_router() {
    let fixture = group_fixture(None).await;
    enable_router(&fixture, None).await;
    let coder = fixture.participants[1].id.clone();
    let llm = Arc::new(RouterLlm::new(RouterReply::Json(
        r#"{"agents":["Planner"]}"#,
    )));

    let (message, report) = run_routed_turn(&fixture, llm.clone(), "@Coder ship it").await;

    assert_eq!(report.agents, vec![coder]);
    assert!(llm.router_requests().is_empty());
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Mention);
}

#[tokio::test]
async fn router_invalid_json_falls_back_to_the_default_responder() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].id.clone();
    enable_router(&fixture, Some(planner.clone())).await;
    let llm = Arc::new(RouterLlm::new(RouterReply::Json("not json at all")));

    let (message, report) = run_routed_turn(&fixture, llm, "who should take this?").await;

    assert_eq!(report.agents, vec![planner]);
    let messages = fixture
        .channels
        .list_messages(&fixture.channel.id, 50)
        .await
        .unwrap();
    assert!(messages.iter().any(|message| {
        message.sender == Sender::System
            && message.content.contains("Routing failed")
            && message.content.contains("the router returned invalid JSON")
    }));
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Default);
    assert_eq!(
        turn.reason.as_deref(),
        Some("the router returned invalid JSON")
    );
    assert!(turn.router_call_id.is_some());
}

#[tokio::test]
async fn router_empty_selection_falls_back_to_the_default_responder() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].id.clone();
    enable_router(&fixture, Some(planner.clone())).await;
    let llm = Arc::new(RouterLlm::new(RouterReply::Json(
        r#"{"agents":[],"reason":"nobody fits"}"#,
    )));

    let (message, report) = run_routed_turn(&fixture, llm, "who should take this?").await;

    assert_eq!(report.agents, vec![planner]);
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Default);
    assert_eq!(turn.reason.as_deref(), Some("the router selected nobody"));
}

#[tokio::test]
async fn router_unknown_names_fall_back_to_the_default_responder() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].id.clone();
    enable_router(&fixture, Some(planner.clone())).await;
    let llm = Arc::new(RouterLlm::new(RouterReply::Json(
        r#"{"agents":["Ghost"],"reason":"unknown"}"#,
    )));

    let (message, report) = run_routed_turn(&fixture, llm, "who should take this?").await;

    assert_eq!(report.agents, vec![planner]);
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Default);
    assert_eq!(
        turn.reason.as_deref(),
        Some("the router named no participant")
    );
}

#[tokio::test]
async fn router_provider_error_falls_back_to_the_default_responder() {
    let fixture = group_fixture(None).await;
    let planner = fixture.participants[0].id.clone();
    enable_router(&fixture, Some(planner.clone())).await;
    let llm = Arc::new(RouterLlm::new(RouterReply::Error));

    let (message, report) = run_routed_turn(&fixture, llm, "who should take this?").await;

    assert_eq!(report.agents, vec![planner]);
    let turn = fixture
        .store
        .get_conversation_turn(&fixture.channel.id, &message.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.source, RouteSource::Default);
    let reason = turn.reason.unwrap_or_default();
    assert!(
        reason.contains("the router call failed"),
        "unexpected reason: {reason}"
    );
}

/// The local workspace id, for services the setup helper does not return.
async fn workspace_id(store: Store) -> cowbot_core::identity::WorkspaceId {
    bootstrap_local(&store)
        .await
        .expect("the local workspace bootstraps")
        .workspace
        .id
}

#[tokio::test]
async fn a_side_question_answers_without_touching_the_conversation() {
    let (store, agent, _service, _channels, channel) = setup().await;
    let llm = Arc::new(RecordingLlm::new());
    let agents = ChannelAgentService::new(
        store.clone(),
        EventBus::default_bus(),
        workspace_id(store.clone()).await,
    );

    let before_messages = store.list_messages(&channel.id, 100).await.unwrap();
    let before_entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();

    let answer = agents
        .ask_side_question(
            &channel.id,
            None,
            "what does the compaction threshold mean?",
            "recording-model",
            llm.clone(),
            ToolRegistry::default(),
            None,
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(answer.agent_id, agent.id);
    assert_eq!(answer.agent_name, agent.name);
    assert!(
        answer.content.starts_with("answer"),
        "got {:?}",
        answer.content
    );

    // Nothing reached the timeline, the branch, or the turn table.
    let after_messages = store.list_messages(&channel.id, 100).await.unwrap();
    assert_eq!(
        after_messages.len(),
        before_messages.len(),
        "a side question must not post a message"
    );
    let after_entries = store
        .list_context_entries(&channel.id, &agent.id)
        .await
        .unwrap();
    assert_eq!(
        after_entries.len(),
        before_entries.len(),
        "a side question must not append a context entry"
    );
    assert!(
        store
            .list_conversation_turns(&channel.id, 100)
            .await
            .unwrap()
            .is_empty(),
        "a side question must not record a routing turn"
    );

    // The question reached the model, and the request carries no branch.
    let requests = llm.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.model, "recording-model");
    assert_eq!(request.messages.len(), 2);
    assert!(request.messages[1]
        .content
        .contains("what does the compaction threshold mean?"));
    assert!(request.messages[1].content.contains("Side question:"));

    // Usage is recorded under its own call kind so the cost stays visible.
    let calls = store.list_llm_calls_for_channel(&channel.id).await.unwrap();
    assert!(
        calls
            .iter()
            .any(|call| call.call_kind == cowbot_core::usage::LlmCallKind::SideQuestion),
        "side question usage should be recorded"
    );
}

#[tokio::test]
async fn a_side_question_strips_the_addressing_mention() {
    let (_store, agent, _service, _channels, channel) = setup().await;
    let llm = Arc::new(RecordingLlm::new());
    let agents = ChannelAgentService::new(
        _store.clone(),
        EventBus::default_bus(),
        workspace_id(_store.clone()).await,
    );

    let answer = agents
        .ask_side_question(
            &channel.id,
            None,
            &format!("@{} why is the sky blue?", agent.name),
            "recording-model",
            llm.clone(),
            ToolRegistry::default(),
            None,
            &options(),
        )
        .await
        .unwrap();
    assert_eq!(answer.agent_id, agent.id);

    let request = &llm.requests()[0];
    let question = request.messages[1].content.clone();
    assert!(
        question.contains("why is the sky blue?"),
        "the question should survive: {question}"
    );
    assert!(
        !question.contains(&format!("@{}", agent.name)),
        "the addressing mention should be stripped: {question}"
    );
}

/// An LLM that asks for `read_file` once, then answers.
///
/// The tool never runs: the point is what the approval gate decides about the
/// call, not what the file contains.
struct ToolCallingLlm {
    calls: Mutex<u32>,
}

#[async_trait]
impl LlmProvider for ToolCallingLlm {
    fn name(&self) -> &str {
        "tool-calling"
    }

    async fn chat_complete(
        &self,
        _request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        let tool_calls = if *calls == 1 {
            vec![cowbot_llm::LlmToolCall {
                id: "call-side".to_string(),
                name: "read_file".to_string(),
                arguments: serde_json::json!({ "path": "notes.md" }),
            }]
        } else {
            Vec::new()
        };
        Ok(ChatCompletionResponse {
            content: Some("answer".to_string()),
            tool_calls,
            finish_reason: Some("stop".to_string()),
            usage: None,
            raw_usage: None,
        })
    }
}

/// An LLM that asks for `write_file` once, then answers.
///
/// `write_file` is `Medium` risk, so Manual mode asks a human for it; the tool
/// never runs, and the point is the approval the call produces.
struct WritingLlm {
    calls: Mutex<u32>,
}

#[async_trait]
impl LlmProvider for WritingLlm {
    fn name(&self) -> &str {
        "writing"
    }

    async fn chat_complete(
        &self,
        _request: &ChatCompletionRequest,
    ) -> CowResult<ChatCompletionResponse> {
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        let tool_calls = if *calls == 1 {
            vec![cowbot_llm::LlmToolCall {
                id: "call-side".to_string(),
                name: "write_file".to_string(),
                arguments: serde_json::json!({ "path": "notes.md", "content": "x" }),
            }]
        } else {
            Vec::new()
        };
        Ok(ChatCompletionResponse {
            content: Some("answer".to_string()),
            tool_calls,
            finish_reason: Some("stop".to_string()),
            usage: None,
            raw_usage: None,
        })
    }
}

/// A side question that calls a tool must reach the approval policy, not fail
/// on an assignment that was never created (ADR-0070).
#[tokio::test]
async fn a_side_question_tool_call_is_authorized_instead_of_erroring() {
    let (store, agent, _service, _channels, channel) = setup().await;
    let workspace = workspace_id(store.clone()).await;
    let agents =
        ChannelAgentService::new(store.clone(), EventBus::default_bus(), workspace.clone());
    let llm = Arc::new(ToolCallingLlm {
        calls: Mutex::new(0),
    });

    // Trusted auto-approves a read-only call, so the loop finishes and the
    // question is answered. Under the old forged assignment id, `authorize`
    // failed before the policy was ever consulted.
    let answer = agents
        .ask_side_question(
            &channel.id,
            None,
            "what is in notes.md?",
            "recording-model",
            llm,
            ToolRegistry::new(),
            None,
            &ChannelTurnOptions {
                approval_level: ApprovalLevel::Trusted,
                ..options()
            },
        )
        .await
        .expect("a side question that calls a tool must not fail");
    assert_eq!(answer.content, "answer");
    assert!(answer.content.contains("answer"));

    // The anchor rows exist so a future approval has somewhere to hang, and
    // they are marked as a side question so the task list hides them.
    let tasks = store.list_tasks(&workspace).await.unwrap();
    let anchors = tasks
        .iter()
        .filter(|task| task.source == TaskSource::SideQuestion)
        .collect::<Vec<_>>();
    assert_eq!(anchors.len(), 1);
    assert_eq!(anchors[0].assigned_agent.as_ref(), Some(&agent.id));
    assert_eq!(anchors[0].title, "Side question");

    let assignments = store
        .list_assignments_for_task(&anchors[0].id)
        .await
        .unwrap();
    assert_eq!(assignments.len(), 1);
    assert_eq!(assignments[0].assignee, agent.id);
    assert_eq!(assignments[0].approval_level, ApprovalLevel::Trusted);
    assert_eq!(
        assignments[0].status,
        cowbot_core::assignment::AssignmentStatus::Cancelled,
        "a side question's anchor must never be claimed by a scheduler"
    );
}

/// Under Manual, the same call waits for a human and the pending approval is
/// attributed to the side question's own task.
#[tokio::test]
async fn a_side_question_tool_call_records_an_approval_when_the_policy_asks() {
    let (store, _agent, _service, _channels, channel) = setup().await;
    let workspace = workspace_id(store.clone()).await;
    let agents =
        ChannelAgentService::new(store.clone(), EventBus::default_bus(), workspace.clone());
    let llm = Arc::new(WritingLlm {
        calls: Mutex::new(0),
    });

    let outcome = agents
        .ask_side_question(
            &channel.id,
            None,
            "write a note",
            "recording-model",
            llm,
            ToolRegistry::new(),
            None,
            &ChannelTurnOptions {
                approval_level: ApprovalLevel::Ask,
                // Short enough that the test does not sit for five minutes.
                approval_timeout: Some(Duration::from_millis(20)),
                ..options()
            },
        )
        .await;

    // The call waited for a human, nobody answered, and the loop carried on
    // without the tool — the same shape a denied tool call takes in a turn.
    let answer = outcome.expect("a denied tool call does not end the question");
    assert_eq!(answer.content, "answer");

    let tasks = store.list_tasks(&workspace).await.unwrap();
    let anchor = tasks
        .iter()
        .find(|task| task.source == TaskSource::SideQuestion)
        .expect("the side question is anchored to a task");
    let approvals = store.list_approvals_for_task(&anchor.id).await.unwrap();
    let mine = approvals
        .first()
        .expect("the approval hangs from the side question's task");
    assert_eq!(mine.tool_call_id, "call-side");
    // Nobody answered it, so the short timeout expired it rather than leaving
    // a card the UI would show forever.
    assert_eq!(mine.status, cowbot_core::approval::ApprovalStatus::Expired);
}

#[tokio::test]
async fn a_conversation_turn_from_a_bridge_asker_records_who_asked() {
    let (store, _agent, service, channels, channel) = setup().await;
    let workspace = store.list_workspaces().await.unwrap()[0].id.clone();
    let integration = cowbot_core::integration::NewIntegration::new(
        &workspace,
        cowbot_core::integration::IntegrationKind::Slack,
        "Support bot",
        "{}",
    );
    store.create_integration(&integration).await.unwrap();
    store
        .bind_integration_channel(&cowbot_core::integration::IntegrationBinding {
            integration_id: integration.id.clone(),
            external_id: "C024".into(),
            channel_id: channel.id.clone(),
            agent_id: None,
        })
        .await
        .unwrap();
    let grace =
        cowbot_core::integration::IntegrationKind::Slack.bridge_user_id(&integration.id, "U024");
    let user = cowbot_core::identity::User {
        id: grace.clone(),
        name: "Grace".into(),
        email: "grace@bridge.local".into(),
        password_hash: String::new(),
        avatar: String::new(),
        created_at: chrono::Utc::now(),
    };
    store.create_user(&user).await.unwrap();
    store
        .add_member(&cowbot_core::identity::Membership::new(
            grace.clone(),
            workspace.clone(),
            cowbot_core::identity::Role::Member,
        ))
        .await
        .unwrap();
    store
        .save_integration_principal(&cowbot_core::integration::IntegrationPrincipal {
            integration_id: integration.id.clone(),
            external_id: "U024".into(),
            user_id: grace.clone(),
            display_name: "Grace".into(),
        })
        .await
        .unwrap();

    let message = channels
        .post_message(&channel.id, Sender::User(grace.0.clone()), "please review")
        .await
        .unwrap();
    let llm = Arc::new(RecordingLlm::new());
    let report = service
        .reply(&channel.id, &message, llm, ToolRegistry::new(), &options())
        .await
        .unwrap();
    assert_eq!(report.tasks.len(), 1);
    let task = store.get_task(&report.tasks[0]).await.unwrap().unwrap();
    let attribution = task.asked_by.expect("the bridge asker is attributed");
    assert_eq!(attribution.line(), "asked by Grace via Slack");
}
