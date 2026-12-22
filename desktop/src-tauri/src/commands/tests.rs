//! Unit tests for the Tauri command layer (pure moves from commands.rs, ADR-0095).

use super::*;
use cowbot_core::assignment::{AssignmentMode, AssignmentOrigin, AssignmentRequester, ReplyMode};
use cowbot_core::conversation::{ContextProjection, ConversationParticipantContext};
use cowbot_core::memory::RecallPreview;

fn draft(name: &str, base_url: &str, model: &str, api_key: Option<&str>) -> ProviderDraft {
    ProviderDraft {
        provider_id: None,
        protocol: config::ProviderProtocol::OpenAi,
        name: name.to_string(),
        base_url: base_url.to_string(),
        models: vec![model.to_string()],
        model: model.to_string(),
        model_metadata: BTreeMap::new(),
        api_key: api_key.map(str::to_string),
        clear_api_key: false,
    }
}

#[test]
fn provider_draft_accepts_camel_case_fields() {
    let draft: ProviderDraft = serde_json::from_value(serde_json::json!({
        "providerId": "p1",
        "protocol": "anthropic",
        "name": "Claude",
        "baseUrl": "https://api.anthropic.com",
        "models": ["claude-sonnet-5-5", "claude-opus-5-5"],
        "model": "claude-sonnet-5-5",
        "modelMetadata": {
            "claude-sonnet-5-5": {
                "context_window": 200000,
                "max_output_tokens": 8192
            }
        },
        "apiKey": "secret",
        "clearApiKey": false
    }))
    .unwrap();

    assert_eq!(draft.provider_id.as_deref(), Some("p1"));
    assert_eq!(draft.protocol, config::ProviderProtocol::Anthropic);
    assert_eq!(draft.base_url, "https://api.anthropic.com");
    assert_eq!(
        draft.models,
        vec![
            "claude-sonnet-5-5".to_string(),
            "claude-opus-5-5".to_string()
        ]
    );
    assert_eq!(
        draft.model_metadata["claude-sonnet-5-5"].context_window,
        Some(200_000)
    );
    assert_eq!(
        draft.model_metadata["claude-sonnet-5-5"].max_output_tokens,
        Some(8_192)
    );
    assert_eq!(draft.api_key.as_deref(), Some("secret"));
    assert!(!draft.clear_api_key);
}

#[test]
fn first_provider_becomes_active() {
    let mut settings = config::AppConfig::default();

    upsert_provider(
        &mut settings,
        &draft(
            "OpenAI",
            "https://api.openai.com/v1",
            "gpt-4o",
            Some("secret"),
        ),
    )
    .unwrap();

    assert_eq!(settings.providers.len(), 1);
    assert_eq!(
        settings.active_provider_id.as_deref(),
        Some(settings.providers[0].id.as_str())
    );
    assert_eq!(settings.providers[0].api_key.as_deref(), Some("secret"));
}

/// The provider form must not be able to take an official provider out of
/// CowBot's hands: a save here would rewrite its source as a manual one.
#[test]
fn editing_an_official_provider_is_refused() {
    let mut settings = config::AppConfig::default();
    settings.providers.push(
        config::make_official_provider(
            "official-2".to_string(),
            "CowBot",
            config::ProviderProtocol::OpenAi,
            "https://api.cowbot.top/v1",
            &["m".to_string()],
            "m",
            Some("sk-1"),
            BTreeMap::new(),
        )
        .unwrap(),
    );
    let mut attempt = draft("Renamed", "https://elsewhere.example/v1", "m", None);
    attempt.provider_id = Some("official-2".to_string());

    let error = upsert_provider(&mut settings, &attempt).unwrap_err();

    assert!(error.contains("managed by CowBot"));
    assert_eq!(settings.providers[0].name, "CowBot");
    assert!(settings.providers[0].source.is_official());
}

/// A key-only session and an account session share one slot. Signing in
/// after a key replaces the provider in place, so conversations pinned to
/// the slot are not stranded on a provider that no longer exists.
#[test]
fn the_official_slot_keeps_its_id_across_a_sign_in() {
    let mut settings = config::AppConfig::default();
    settings.providers.push(
        config::make_official_key_provider(
            "official-key".to_string(),
            "CowBot",
            config::ProviderProtocol::OpenAi,
            "https://api.cowbot.top/v1",
            &["m".to_string()],
            "m",
            Some("sk-1"),
            BTreeMap::new(),
        )
        .unwrap(),
    );
    let signed_in = official::SignIn {
        session: "usc_abc".to_string(),
        expires_in_ms: None,
        user: official::SignedInUser {
            id: 2,
            username: "alice".to_string(),
        },
    };

    assert_eq!(official_slot(&settings).as_deref(), Some("official-key"));

    let provider = official_provider(&signed_in, &models(), "sk-2", &settings).unwrap();

    assert_eq!(provider.id, "official-key");
    assert!(provider.source.is_account());
}

fn models() -> Vec<official::OfficialModel> {
    vec![official::OfficialModel {
        id: "m".to_string(),
        ..official::OfficialModel::default()
    }]
}

/// With no official provider yet, each path names its own slot: the account
/// one by user id, the key one by a constant.
#[test]
fn the_first_official_provider_gets_the_paths_own_id() {
    let settings = config::AppConfig::default();
    let signed_in = official::SignIn {
        session: "usc_abc".to_string(),
        expires_in_ms: None,
        user: official::SignedInUser {
            id: 2,
            username: "alice".to_string(),
        },
    };

    assert_eq!(official_slot(&settings), None);
    assert_eq!(
        official_provider(&signed_in, &models(), "sk-1", &settings)
            .unwrap()
            .id,
        "official-2"
    );
    assert_eq!(
        official_key_provider(&models(), "sk-1", &settings, "official-key".to_string())
            .unwrap()
            .id,
        "official-key"
    );
}

/// A key made on the site carries the gateway's prices, so Settings → Usage
/// can price official turns without the user typing anything.
#[test]
fn a_key_only_provider_carries_the_gateways_prices() {
    let settings = config::AppConfig::default();
    let priced = vec![official::OfficialModel {
        id: "m".to_string(),
        input_price_usd_per_mtok: Some(0.27),
        output_price_usd_per_mtok: Some(1.1),
        ..official::OfficialModel::default()
    }];

    let provider =
        official_key_provider(&priced, "sk-1", &settings, "official-key".to_string()).unwrap();

    let metadata = &provider.model_metadata["m"];
    assert_eq!(metadata.input_per_million.as_deref(), Some("0.27"));
    assert_eq!(metadata.pricing_currency.as_deref(), Some("USD"));
}

/// The card answers a failure in its own language, so the kind has to reach
/// the frontend; the gateway's message rides along after it.
#[test]
fn an_official_failure_names_its_kind() {
    let refused = official_error(official::OfficialError::Unauthorized(
        "Invalid username or password".to_string(),
    ));

    assert_eq!(
        refused,
        "official:unauthorized:Invalid username or password"
    );
    let mut parts = refused.splitn(3, ':');
    assert_eq!(parts.next(), Some("official"));
    assert_eq!(parts.next(), Some("unauthorized"));
    assert_eq!(parts.next(), Some("Invalid username or password"));
}

#[test]
fn saving_a_provider_keeps_its_protocol() {
    let mut settings = config::AppConfig::default();
    let mut claude = draft(
        "Claude",
        "https://api.anthropic.com",
        "claude-sonnet-5-5",
        None,
    );
    claude.protocol = config::ProviderProtocol::Anthropic;

    upsert_provider(&mut settings, &claude).unwrap();

    assert_eq!(
        settings.providers[0].protocol,
        config::ProviderProtocol::Anthropic
    );
}

#[test]
fn updating_with_a_blank_key_keeps_the_stored_key() {
    let mut settings = config::AppConfig::default();
    upsert_provider(
        &mut settings,
        &draft(
            "OpenAI",
            "https://api.openai.com/v1",
            "gpt-4o",
            Some("secret"),
        ),
    )
    .unwrap();
    let id = settings.providers[0].id.clone();

    let mut update = draft(
        "Renamed",
        "https://api.example.com/v1",
        "example-model",
        None,
    );
    update.provider_id = Some(id);
    upsert_provider(&mut settings, &update).unwrap();

    assert_eq!(settings.providers[0].name, "Renamed");
    assert_eq!(settings.providers[0].base_url, "https://api.example.com/v1");
    assert_eq!(settings.providers[0].api_key.as_deref(), Some("secret"));
}

#[test]
fn saving_a_provider_keeps_every_model() {
    let mut settings = config::AppConfig::default();
    let mut openai = draft(
        "OpenAI",
        "https://api.openai.com/v1",
        "gpt-4o",
        Some("secret"),
    );
    openai.models = vec![
        "gpt-4o".to_string(),
        "gpt-4o-mini".to_string(),
        "gpt-4o".to_string(),
    ];

    upsert_provider(&mut settings, &openai).unwrap();

    assert_eq!(
        settings.providers[0].models,
        vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()]
    );
}

#[test]
fn switching_the_active_model_keeps_the_stored_key() {
    let mut settings = config::AppConfig::default();
    upsert_provider(
        &mut settings,
        &draft(
            "OpenAI",
            "https://api.openai.com/v1",
            "gpt-4o",
            Some("secret"),
        ),
    )
    .unwrap();
    let id = settings.providers[0].id.clone();

    let mut update = draft("OpenAI", "https://api.openai.com/v1", "gpt-4o-mini", None);
    update.provider_id = Some(id);
    update.models = vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()];
    upsert_provider(&mut settings, &update).unwrap();

    assert_eq!(settings.providers[0].model, "gpt-4o-mini");
    assert_eq!(
        settings.providers[0].models,
        vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()]
    );
    assert_eq!(settings.providers[0].api_key.as_deref(), Some("secret"));
}

#[test]
fn clearing_the_key_removes_it() {
    let mut settings = config::AppConfig::default();
    upsert_provider(
        &mut settings,
        &draft(
            "OpenAI",
            "https://api.openai.com/v1",
            "gpt-4o",
            Some("secret"),
        ),
    )
    .unwrap();
    let id = settings.providers[0].id.clone();

    let mut update = draft("OpenAI", "https://api.openai.com/v1", "gpt-4o", None);
    update.provider_id = Some(id);
    update.clear_api_key = true;
    upsert_provider(&mut settings, &update).unwrap();

    assert!(settings.providers[0].api_key.is_none());
}

#[test]
fn adding_a_second_provider_keeps_the_active_one() {
    let mut settings = config::AppConfig::default();
    upsert_provider(
        &mut settings,
        &draft("First", "https://api.openai.com/v1", "gpt-4o", None),
    )
    .unwrap();
    let first_id = settings.providers[0].id.clone();

    upsert_provider(
        &mut settings,
        &draft("Second", "https://api.example.org/v1", "other-model", None),
    )
    .unwrap();

    assert_eq!(settings.providers.len(), 2);
    assert_eq!(
        settings.active_provider_id.as_deref(),
        Some(first_id.as_str())
    );
}

#[test]
fn updating_an_unknown_provider_fails() {
    let mut settings = config::AppConfig::default();

    let mut update = draft("Name", "https://api.example.com/v1", "model", None);
    update.provider_id = Some("missing".to_string());

    assert!(upsert_provider(&mut settings, &update).is_err());
    assert!(settings.providers.is_empty());
}

#[test]
fn exported_packages_get_the_cowpkg_extension() {
    assert_eq!(
        package_output_path("backup").unwrap(),
        PathBuf::from("backup.cowpkg")
    );
    assert_eq!(
        package_output_path("backup.COWPKG").unwrap(),
        PathBuf::from("backup.COWPKG")
    );
    assert_eq!(
        package_output_path("backup.zip").unwrap(),
        PathBuf::from("backup.cowpkg")
    );
    assert!(package_output_path("   ").is_err());
}

fn context_with_tokens(total: u32) -> ConversationContext {
    ConversationContext {
        channel_id: ChannelId::new("channel-1"),
        agent_id: AgentId::new("agent-1"),
        model: "test-model".to_string(),
        provider_id: Some("provider-1".to_string()),
        projection: ContextProjection {
            system_tokens: total,
            ..ContextProjection::default()
        },
        cache_last_turn: CacheUsageSummary::default(),
        cache_conversation: CacheUsageSummary::default(),
        participants: Vec::new(),
    }
}

#[test]
fn context_view_maps_usage_states_and_unknown_windows() {
    let settings = cowbot_core::conversation::ConversationSettings::new(
        ChannelId::new("channel-1"),
        Some("provider-1".to_string()),
        "test-model",
    );

    let neutral = context_view_from_parts(
        context_with_tokens(5_000),
        &settings,
        &HashMap::new(),
        Some(10_000),
        Some(1_000),
    );
    assert_eq!(neutral.usable_tokens, Some(7_976));
    assert_eq!(neutral.total_tokens, 5_000);
    assert!(neutral.percent_used.unwrap() > 62.0);
    assert!(neutral.percent_used.unwrap() < 63.0);
    assert_eq!(neutral.state, ContextUsageState::Neutral);
    assert_eq!(neutral.compact_threshold, 80);
    assert!(!neutral.auto_compact);
    assert_eq!(neutral.participants.len(), 1);
    assert_eq!(neutral.participants[0].agent_id, "agent-1");
    assert!(!neutral.router_enabled);
    assert_eq!(neutral.default_responder, None);

    let warning = context_view_from_parts(
        context_with_tokens(6_000),
        &settings,
        &HashMap::new(),
        Some(10_000),
        Some(1_000),
    );
    assert_eq!(warning.state, ContextUsageState::Warning);

    let danger = context_view_from_parts(
        context_with_tokens(7_500),
        &settings,
        &HashMap::new(),
        Some(10_000),
        Some(1_000),
    );
    assert_eq!(danger.state, ContextUsageState::Danger);

    let full = context_view_from_parts(
        context_with_tokens(8_000),
        &settings,
        &HashMap::new(),
        Some(10_000),
        Some(1_000),
    );
    assert_eq!(full.state, ContextUsageState::Full);

    let unknown = context_view_from_parts(
        context_with_tokens(5_000),
        &settings,
        &HashMap::new(),
        None,
        None,
    );
    assert_eq!(unknown.state, ContextUsageState::Unknown);
    assert_eq!(unknown.percent_used, None);
    assert_eq!(unknown.usable_tokens, None);
    assert_eq!(unknown.total_tokens, 5_000);
}

#[test]
fn context_view_adds_tool_schema_tokens_to_the_total() {
    let settings = cowbot_core::conversation::ConversationSettings::new(
        ChannelId::new("channel-1"),
        None,
        "test-model",
    );
    let mut tool_tokens = HashMap::new();
    tool_tokens.insert(AgentId::new("agent-1"), 250);
    let view = context_view_from_parts(
        context_with_tokens(1_000),
        &settings,
        &tool_tokens,
        Some(10_000),
        None,
    );
    assert_eq!(view.tool_tokens, 250);
    assert_eq!(view.total_tokens, 1_250);
}

#[test]
fn context_view_reports_the_token_counter_source() {
    let settings = cowbot_core::conversation::ConversationSettings::new(
        ChannelId::new("channel-1"),
        None,
        "gpt-4o",
    );
    let mut context = context_with_tokens(1_000);
    context.projection.token_source = TokenSource::Tiktoken;
    context.projection.token_counter = Some("o200k_base".to_string());

    let view = context_view_from_parts(context, &settings, &HashMap::new(), Some(10_000), None);
    assert_eq!(view.token_source, TokenSource::Tiktoken);
    assert_eq!(view.token_counter.as_deref(), Some("o200k_base"));

    // An old payload without a source field defaults to an estimate.
    let estimated = context_view_from_parts(
        context_with_tokens(1_000),
        &settings,
        &HashMap::new(),
        None,
        None,
    );
    assert_eq!(estimated.token_source, TokenSource::Estimate);
    assert!(estimated.token_counter.is_none());
}

#[test]
fn context_view_builds_one_entry_per_participant() {
    let settings = cowbot_core::conversation::ConversationSettings::group(
        ChannelId::new("channel-1"),
        None,
        "test-model",
        Some(AgentId::new("agent-2")),
    );
    let mut context = context_with_tokens(1_000);
    context.participants = vec![
        ConversationParticipantContext {
            agent_id: AgentId::new("agent-1"),
            agent_name: "Planner".to_string(),
            projection: ContextProjection {
                system_tokens: 1_000,
                ..ContextProjection::default()
            },
            memory_tokens: 50,
            cache_last_run: CacheUsageSummary::default(),
            cache_conversation: CacheUsageSummary::default(),
        },
        ConversationParticipantContext {
            agent_id: AgentId::new("agent-2"),
            agent_name: "Coder".to_string(),
            projection: ContextProjection {
                system_tokens: 2_000,
                ..ContextProjection::default()
            },
            memory_tokens: 0,
            cache_last_run: CacheUsageSummary::default(),
            cache_conversation: CacheUsageSummary::default(),
        },
    ];
    let mut tool_tokens = HashMap::new();
    tool_tokens.insert(AgentId::new("agent-1"), 100);
    tool_tokens.insert(AgentId::new("agent-2"), 300);

    let view = context_view_from_parts(context, &settings, &tool_tokens, Some(10_000), Some(1_000));

    assert_eq!(view.participants.len(), 2);
    assert_eq!(view.participants[0].agent_name, "Planner");
    assert_eq!(view.participants[0].total_tokens, 1_150);
    assert_eq!(view.participants[0].memory_tokens, 50);
    assert_eq!(view.memory_tokens, 50);
    assert_eq!(view.participants[1].agent_name, "Coder");
    assert_eq!(view.participants[1].total_tokens, 2_300);
    assert!(!view.router_enabled);
    assert_eq!(view.default_responder.as_deref(), Some("agent-2"));
    // The top-level fields mirror the first participant.
    assert_eq!(view.agent_id, "agent-1");
    assert_eq!(view.total_tokens, 1_150);
}

fn assignment_with(status: AssignmentStatus) -> Assignment {
    let mut assignment = Assignment::new_root(
        TaskId::new("task-1"),
        AssignmentOrigin::User,
        AssignmentRequester::System,
        AgentId::new("agent-1"),
        AssignmentMode::Work,
        ReplyMode::Resume,
        ApprovalLevel::Ask,
    );
    assignment.status = status;
    assignment
}

#[test]
fn overview_status_prioritizes_active_work() {
    use AssignmentStatus::*;

    assert_eq!(overview_status(&[]), "queued");
    assert_eq!(
        overview_status(&[
            assignment_with(Queued),
            assignment_with(NeedsInput),
            assignment_with(Waiting),
        ]),
        "needs_input"
    );
    assert_eq!(
        overview_status(&[assignment_with(Queued), assignment_with(Waiting)]),
        "waiting"
    );
    assert_eq!(
        overview_status(&[assignment_with(Queued), assignment_with(Resume)]),
        "resume"
    );
    assert_eq!(
        overview_status(&[assignment_with(Queued), assignment_with(Running)]),
        "running"
    );
    assert_eq!(
        overview_status(&[assignment_with(Completed), assignment_with(Failed)]),
        "failed"
    );
    assert_eq!(
        overview_status(&[assignment_with(Cancelled), assignment_with(Cancelled)]),
        "cancelled"
    );
    assert_eq!(
        overview_status(&[assignment_with(Completed), assignment_with(Completed)]),
        "completed"
    );
}

#[test]
fn overview_details_prefer_the_last_error() {
    let mut assignment = assignment_with(AssignmentStatus::Failed);
    assert_eq!(overview_detail(&assignment), None);
    assignment.outcome = Some(AssignmentOutcome::Failed {
        error: "boom".to_string(),
    });
    assert_eq!(overview_detail(&assignment), Some("boom".to_string()));
    assignment.last_error = Some("stalled".to_string());
    assert_eq!(overview_detail(&assignment), Some("stalled".to_string()));
}

fn preview_plan(tokens: u32) -> PromptPlan {
    PromptPlan {
        kind: PromptKind::Conversation,
        model: "gpt-4o".to_string(),
        provider_id: Some("provider-1".to_string()),
        slots: Vec::new(),
        messages: Vec::new(),
        memory: None,
        recall: RecallPreview {
            enabled: true,
            query: String::new(),
            block: None,
            estimated_tokens: 0,
            budget_tokens: 100,
            notes_budget_tokens: 100,
            notes_tokens: 0,
            candidates: Vec::new(),
        },
        tools: Vec::new(),
        projection: ContextProjection {
            system_tokens: tokens,
            ..ContextProjection::default()
        },
        auto_compact: true,
        compact_threshold: 80,
    }
}

fn preview_view(tokens: u32, window: Option<u32>, output: Option<u32>) -> ContextPreviewView {
    ContextPreviewView::from_plan(
        PromptKind::Conversation,
        Some("channel-1".to_string()),
        None,
        None,
        "agent-1".to_string(),
        "Planner".to_string(),
        "Design review".to_string(),
        preview_plan(tokens),
        window,
        output,
    )
}

#[test]
fn context_preview_view_reports_the_over_budget_state() {
    let over = preview_view(8_000, Some(10_000), Some(1_000));
    assert_eq!(over.usable_tokens, Some(7_976));
    assert_eq!(over.request_tokens, 8_000);
    assert!(over.over_budget);
    assert_eq!(over.state, ContextUsageState::Full);
    assert_eq!(over.title, "Design review");

    let inside = preview_view(1_000, Some(10_000), Some(1_000));
    assert!(!inside.over_budget);
    assert_eq!(inside.state, ContextUsageState::Neutral);

    let unknown = preview_view(8_000, None, None);
    assert_eq!(unknown.percent_used, None);
    assert_eq!(unknown.state, ContextUsageState::Unknown);
    assert!(!unknown.over_budget);
}

fn test_task(channel_id: &ChannelId) -> Task {
    Task::new("Do the work", "A result")
        .with_channel(channel_id.clone())
        .assign_to(cowbot_core::agent::AgentId::new("agent-1"))
}

fn test_assignment(task: &Task, status: AssignmentStatus) -> Assignment {
    let mut assignment = Assignment::new_root(
        task.id.clone(),
        AssignmentOrigin::User,
        AssignmentRequester::User("user-1".to_string()),
        cowbot_core::agent::AgentId::new("agent-1"),
        AssignmentMode::Work,
        ReplyMode::None,
        ApprovalLevel::Ask,
    );
    assignment.status = status;
    assignment
}

#[test]
fn session_status_folds_channel_tasks_and_newest_message() {
    let channel_id = ChannelId::new("channel-1");
    let task = test_task(&channel_id);
    let other_channel = ChannelId::new("channel-2");
    let other_task = test_task(&other_channel);
    let turn_task = {
        let mut task = test_task(&channel_id);
        task.source = cowbot_core::task::TaskSource::ChannelTurn;
        task
    };
    let assignments = vec![
        test_assignment(&task, AssignmentStatus::Running),
        test_assignment(&other_task, AssignmentStatus::Failed),
    ];
    let input = session_status_input(
        &channel_id,
        &[task.clone(), other_task, turn_task],
        &assignments,
        &[],
        None,
    );
    assert_eq!(input.running_assignments, 1);
    assert_eq!(input.failed_assignments, 0);
    assert_eq!(input.status(Utc::now()), SessionStatus::Working);

    let parked = vec![test_assignment(&task, AssignmentStatus::NeedsInput)];
    let input = session_status_input(&channel_id, std::slice::from_ref(&task), &parked, &[], None);
    assert_eq!(input.status(Utc::now()), SessionStatus::NeedsYou);

    let completed = vec![test_assignment(&task, AssignmentStatus::Completed)];
    let reply = ChannelMessage::new(
        channel_id.clone(),
        cowbot_core::channel::Sender::Agent(cowbot_core::agent::AgentId::new("agent-1")),
        "all done",
    );
    let input = session_status_input(&channel_id, &[task], &completed, &[], Some(&reply));
    assert!(message_marks_unread(&reply));
    assert_eq!(input.status(Utc::now()), SessionStatus::Done);
    assert_eq!(input.last_activity, Some(reply.created_at));
}

#[test]
fn session_state_file_round_trips_read_and_mute_flags() {
    let root = tempfile::tempdir().unwrap();
    let config_path = root.path().join("config.json");
    let channel_id = ChannelId::new("channel-1");
    let scope = "local/cowbot.db";

    assert!(!channel_is_muted(&config_path, scope, &channel_id));
    let flags = update_session_flags(&config_path, scope, &channel_id, |flags| {
        flags.muted = true;
        flags.last_read_at = Some(Utc::now());
    })
    .unwrap();
    assert!(flags.muted);
    assert!(channel_is_muted(&config_path, scope, &channel_id));
    // The scope is part of the key: another workspace does not see the mute.
    assert!(!channel_is_muted(&config_path, "server/ws-2", &channel_id));
    assert_eq!(
        session_state_path_from(&config_path),
        root.path().join("session-state.json")
    );

    let read_at = Utc::now();
    update_session_flags(&config_path, scope, &channel_id, |flags| {
        flags.muted = false;
        flags.last_read_at = Some(read_at);
    })
    .unwrap();
    let flags = session_flags(&config_path, scope, &channel_id);
    assert_eq!(flags.last_read_at, Some(read_at));
    assert!(!flags.is_unread_at(read_at));
    assert!(flags.is_unread_at(read_at + chrono::Duration::seconds(1)));
}

#[test]
fn notification_sound_accepts_only_known_choices() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("config.json");
    let config = config::AppConfig {
        notifications_sound: "chime".to_string(),
        ..Default::default()
    };
    config::save(&path, &config).unwrap();
    assert_eq!(config::load(&path).unwrap().notifications_sound, "chime");
    assert_eq!(
        crate::notify::sound_for(&config::load(&path).unwrap().notifications_sound),
        crate::notify::NotificationSound::Named("Chime")
    );
}

#[test]
fn list_commands_serializes_every_catalogue_entry() {
    let commands = list_commands();
    assert_eq!(commands.len(), command_catalogue().len());

    let json = serde_json::to_value(&commands).expect("command catalogue serializes");
    let approval = json
        .as_array()
        .expect("catalogue is a list")
        .iter()
        .find(|command| command["name"] == "approval")
        .expect("approval is catalogued");
    assert_eq!(approval["target"], "chat");
    assert_eq!(approval["args"][0]["kind"], "choice");
    assert_eq!(
        approval["args"][0]["choices"],
        serde_json::json!(cowbot_core::command::APPROVAL_CHOICES)
    );

    let compact = json
        .as_array()
        .expect("catalogue is a list")
        .iter()
        .find(|command| command["name"] == "compact")
        .expect("compact is catalogued");
    assert_eq!(compact["target"], "conversation");
    assert_eq!(compact["args"][0]["kind"], "participant");
    assert_eq!(compact["args"][0]["choices"], serde_json::json!([]));
}

#[test]
fn parse_command_crosses_ipc_in_a_flat_shape() {
    assert_eq!(
        serde_json::to_value(parse_command("hello".to_string())).expect("serializes"),
        serde_json::json!({ "kind": "not_a_command" })
    );
    assert_eq!(
        serde_json::to_value(parse_command("/pin".to_string())).expect("serializes"),
        serde_json::json!({
            "kind": "invocation",
            "name": "pin",
            "args": [],
            "raw_args": "",
        })
    );
    assert_eq!(
        serde_json::to_value(parse_command("/task write it".to_string())).expect("serializes"),
        serde_json::json!({
            "kind": "invocation",
            "name": "task",
            "args": ["write", "it"],
            "raw_args": "write it",
        })
    );
    assert_eq!(
        serde_json::to_value(parse_command("/nope".to_string())).expect("serializes"),
        serde_json::json!({ "kind": "unknown", "name": "nope" })
    );
    assert_eq!(
        serde_json::to_value(parse_command("/rename".to_string())).expect("serializes"),
        serde_json::json!({
            "kind": "missing_argument",
            "name": "rename",
            "usage": "/rename <name>",
        })
    );
}
