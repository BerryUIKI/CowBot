use std::sync::Arc;

use cowbot_bus::bus::RecordingBus;
use cowbot_bus::EventBus;
use cowbot_core::agent::AgentProfile;
use cowbot_core::channel::Sender;
use cowbot_core::event::EventPayload;
use cowbot_core::turn::{TurnEvent, TurnTarget};
use cowbot_llm::MockLlmProvider;
use cowbot_service::{bootstrap_local, ChannelAgentService, ChannelService, ChannelTurnOptions};
use cowbot_store::Store;
use cowbot_tools::ToolRegistry;

async fn setup() -> (
    Store,
    ChannelAgentService,
    ChannelService,
    cowbot_core::channel::Channel,
) {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let bus = EventBus::default_bus();
    let context = bootstrap_local(&store).await.unwrap();
    store
        .upsert_agent(
            &context.workspace.id,
            &AgentProfile::new("Planner", "Architect", "Plan", "Careful"),
        )
        .await
        .unwrap();

    let channels = ChannelService::new(store.clone(), bus.clone());
    let channel = channels
        .create_channel(&context.workspace.id, "general", "")
        .await
        .unwrap();
    let agents = ChannelAgentService::new(store.clone(), bus, context.workspace.id.clone());
    (store, agents, channels, channel)
}

fn options() -> ChannelTurnOptions {
    ChannelTurnOptions::default()
}

#[tokio::test]
async fn a_mentioned_agent_answers_in_the_channel() {
    let (store, agents, channels, channel) = setup().await;

    let question = channels
        .post_message(
            &channel.id,
            Sender::User("user-1".to_string()),
            "@Planner what next?",
        )
        .await
        .unwrap();

    let report = agents
        .reply(
            &channel.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.agents.len(), 1);
    assert_eq!(report.tasks.len(), 1);

    let messages = channels.list_messages(&channel.id, 20).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert!(matches!(messages[1].sender, Sender::Agent(_)));
    assert!(messages[1].content.contains("what next?"));

    // The turn is recorded as normal task history, so it shows up in Tasks.
    let tasks = store
        .list_tasks(&store.list_workspaces().await.unwrap()[0].id)
        .await
        .unwrap();
    assert_eq!(tasks.len(), 1);
    assert!(tasks[0].description.contains("#general"));
    assert!(tasks[0].description.contains("CowBot"));
    assert!(tasks[0].description.contains("Workspace agents"));
}

#[tokio::test]
async fn unknown_mentions_produce_a_system_notice() {
    let (_, agents, channels, channel) = setup().await;

    let question = channels
        .post_message(
            &channel.id,
            Sender::User("user-1".to_string()),
            "@Nobody hello",
        )
        .await
        .unwrap();
    let report = agents
        .reply(
            &channel.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();

    assert!(report.is_empty());
    assert_eq!(report.unknown_mentions, vec!["Nobody"]);

    let messages = channels.list_messages(&channel.id, 20).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert!(matches!(messages[1].sender, Sender::System));
    assert!(messages[1].content.contains("@Planner"));
}

#[tokio::test]
async fn messages_without_mentions_stay_silent() {
    let (_, agents, channels, channel) = setup().await;

    let question = channels
        .post_message(
            &channel.id,
            Sender::User("user-1".to_string()),
            "just thinking",
        )
        .await
        .unwrap();
    let report = agents
        .reply(
            &channel.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();

    assert!(report.is_empty());
    let messages = channels.list_messages(&channel.id, 20).await.unwrap();
    assert_eq!(messages.len(), 1);
}

#[tokio::test]
async fn team_mentions_answer_once_per_agent() {
    let (store, agents, channels, channel) = setup().await;
    let workspace = store.list_workspaces().await.unwrap()[0].id.clone();
    store
        .upsert_agent(
            &workspace,
            &AgentProfile::new("Writer", "Writer", "Write", "Clear"),
        )
        .await
        .unwrap();

    let question = channels
        .post_message(
            &channel.id,
            Sender::User("user-1".to_string()),
            "@team status?",
        )
        .await
        .unwrap();
    let report = agents
        .reply(
            &channel.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.agents.len(), 2);
    let messages = channels.list_messages(&channel.id, 20).await.unwrap();
    let replies = messages
        .iter()
        .filter(|message| matches!(message.sender, Sender::Agent(_)))
        .count();
    assert_eq!(replies, 2);
}

#[tokio::test]
async fn a_direct_conversation_answers_without_a_mention() {
    let (store, agents, channels, _) = setup().await;
    let workspace = store.list_workspaces().await.unwrap()[0].id.clone();
    let planner = store
        .list_agents(&workspace)
        .await
        .unwrap()
        .into_iter()
        .find(|agent| agent.name == "Planner")
        .unwrap();

    let direct = channels
        .ensure_agent_channel(&workspace, &planner)
        .await
        .unwrap();
    assert_eq!(direct.agent_id.as_ref(), Some(&planner.id));

    // The conversation is provisioned once and reused afterwards.
    let again = channels
        .ensure_agent_channel(&workspace, &planner)
        .await
        .unwrap();
    assert_eq!(again.id, direct.id);

    let question = channels
        .post_message(&direct.id, Sender::User("user-1".to_string()), "what next?")
        .await
        .unwrap();
    let report = agents
        .reply(
            &direct.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.agents, vec![planner.id]);
    assert_eq!(report.tasks.len(), 1);
    assert!(report.unknown_mentions.is_empty());

    let messages = channels.list_messages(&direct.id, 20).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert!(matches!(messages[1].sender, Sender::Agent(_)));
    assert!(messages[1].content.contains("what next?"));

    let tasks = store.list_tasks(&workspace).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert!(tasks[0].description.contains("direct conversation"));
    assert!(tasks[0].description.contains("CowBot"));
    assert!(tasks[0].description.contains("Workspace agents"));
}

#[tokio::test]
async fn a_direct_conversation_ignores_mentions_of_others() {
    let (store, agents, channels, _) = setup().await;
    let workspace = store.list_workspaces().await.unwrap()[0].id.clone();
    let planner = store
        .list_agents(&workspace)
        .await
        .unwrap()
        .into_iter()
        .find(|agent| agent.name == "Planner")
        .unwrap();
    store
        .upsert_agent(
            &workspace,
            &AgentProfile::new("Writer", "Writer", "Write", "Clear"),
        )
        .await
        .unwrap();

    let direct = channels
        .ensure_agent_channel(&workspace, &planner)
        .await
        .unwrap();
    let question = channels
        .post_message(
            &direct.id,
            Sender::User("user-1".to_string()),
            "@Writer and @team, what next?",
        )
        .await
        .unwrap();
    let report = agents
        .reply(
            &direct.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();

    assert_eq!(report.agents, vec![planner.id]);
    assert_eq!(report.tasks.len(), 1);

    let messages = channels.list_messages(&direct.id, 20).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert!(messages
        .iter()
        .all(|message| !matches!(message.sender, Sender::System)));
}

/// A direct-chat reply must publish a turn the desktop can place.
///
/// The desktop draws a streaming bubble only for a turn whose target names the
/// channel it has open. A channel mention turn that published a task target
/// instead streamed its text into a turn the UI never showed, and the user saw
/// the typing dots until the stored message arrived in one block.
#[tokio::test]
async fn a_channel_turn_streams_into_the_channel_it_belongs_to() {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let recorder = RecordingBus::new();
    let bus = recorder.bus().clone();
    let context = bootstrap_local(&store).await.unwrap();
    store
        .upsert_agent(
            &context.workspace.id,
            &AgentProfile::new("Planner", "Architect", "Plan", "Careful"),
        )
        .await
        .unwrap();
    let channels = ChannelService::new(store.clone(), bus.clone());
    let channel = channels
        .create_channel(&context.workspace.id, "general", "")
        .await
        .unwrap();
    let agents = ChannelAgentService::new(store.clone(), bus, context.workspace.id.clone());

    let question = channels
        .post_message(
            &channel.id,
            Sender::User("user-1".to_string()),
            "@Planner what next?",
        )
        .await
        .unwrap();

    agents
        .reply(
            &channel.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();

    let turns: Vec<TurnEvent> = recorder
        .events()
        .into_iter()
        .filter_map(|event| match event.payload {
            EventPayload::Turn(turn) => Some(turn),
            _ => None,
        })
        .collect();

    let started = turns
        .iter()
        .find(|event| matches!(event, TurnEvent::TurnStarted { .. }))
        .expect("the turn announced itself");
    match started {
        TurnEvent::TurnStarted { target, .. } => match target {
            TurnTarget::Conversation { channel_id, .. } => {
                assert_eq!(
                    channel_id.0, channel.id.0,
                    "the turn must name the channel the reply lands in"
                );
            }
            other => panic!("a channel reply published a non-channel target: {other:?}"),
        },
        _ => unreachable!(),
    }

    let text: String = turns
        .iter()
        .filter_map(|event| match event {
            TurnEvent::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !text.is_empty(),
        "the reply streamed as deltas, not one stored message"
    );
}

// -- connector attribution (ADR-0091) ---------------------------------------

/// A group channel bound to an active Mattermost integration, with one bridge
/// sender on its asker list.
async fn bridged_setup() -> (
    Store,
    ChannelAgentService,
    ChannelService,
    cowbot_core::channel::Channel,
    cowbot_core::identity::UserId,
) {
    let (store, agents, channels, channel) = setup().await;
    let workspace = store.list_workspaces().await.unwrap()[0].id.clone();
    let integration = cowbot_core::integration::NewIntegration::new(
        &workspace,
        cowbot_core::integration::IntegrationKind::Mattermost,
        "Support bot",
        "{}",
    );
    store.create_integration(&integration).await.unwrap();
    store
        .bind_integration_channel(&cowbot_core::integration::IntegrationBinding {
            integration_id: integration.id.clone(),
            external_id: "town-square".into(),
            channel_id: channel.id.clone(),
            agent_id: None,
        })
        .await
        .unwrap();
    let grace = cowbot_core::integration::IntegrationKind::Mattermost
        .bridge_user_id(&integration.id, "mm-1");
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
        .integration_principal(&integration.id, "mm-1")
        .await
        .unwrap();
    store
        .save_integration_principal(&cowbot_core::integration::IntegrationPrincipal {
            integration_id: integration.id.clone(),
            external_id: "mm-1".into(),
            user_id: grace.clone(),
            display_name: "Grace".into(),
        })
        .await
        .unwrap();
    store
        .add_integration_asker(&integration.id, "town-square", &grace)
        .await
        .unwrap();
    (store, agents, channels, channel, grace)
}

#[tokio::test]
async fn a_bridge_askers_turn_records_who_asked_on_the_task() {
    let (store, agents, channels, channel, grace) = bridged_setup().await;
    let workspace = store.list_workspaces().await.unwrap()[0].id.clone();

    let question = channels
        .post_message(
            &channel.id,
            Sender::User(grace.0.clone()),
            "@Planner what next?",
        )
        .await
        .unwrap();
    let report = agents
        .reply(
            &channel.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();
    assert_eq!(report.tasks.len(), 1);

    let task = store
        .get_task(&report.tasks[0])
        .await
        .unwrap()
        .expect("the task was stored");
    let attribution = task.asked_by.expect("the bridge asker is attributed");
    assert_eq!(attribution.name, "Grace");
    assert_eq!(
        attribution.platform,
        cowbot_core::integration::IntegrationKind::Mattermost
    );
    assert_eq!(attribution.user_id, grace);
    assert_eq!(attribution.line(), "asked by Grace via Mattermost");

    let tasks = store.list_tasks(&workspace).await.unwrap();
    assert_eq!(
        tasks[0].asked_by.as_ref().map(|a| a.line()),
        Some("asked by Grace via Mattermost".into())
    );
}

#[tokio::test]
async fn a_desktop_users_turn_carries_no_attribution() {
    let (store, agents, channels, channel) = setup().await;
    let workspace = store.list_workspaces().await.unwrap()[0].id.clone();
    let question = channels
        .post_message(
            &channel.id,
            Sender::User("user-1".to_string()),
            "@Planner what next?",
        )
        .await
        .unwrap();
    let report = agents
        .reply(
            &channel.id,
            &question,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            &options(),
        )
        .await
        .unwrap();
    assert_eq!(report.tasks.len(), 1);
    let task = store.get_task(&report.tasks[0]).await.unwrap().unwrap();
    assert!(task.asked_by.is_none());
    let tasks = store.list_tasks(&workspace).await.unwrap();
    assert!(tasks[0].asked_by.is_none());
}
