//! Tests for the local client (moved from local.rs, ADR-0095).

use super::*;
use crate::{AgentUpdate, AuditEvent, Client, NewBinding, NewConversation, NewIntegrationRequest};
use cowbot_core::agent::AgentId;
use cowbot_core::approval::{Approval, ApprovalLevel, ApprovalStatus};
use cowbot_core::assignment::{AssignmentEventKind, AssignmentMode, AssignmentOrigin, ReplyMode};
use cowbot_core::conversation::{ConversationMode, RouteSource};
use cowbot_core::integration::IntegrationKind;
use cowbot_core::run::{Run, RunStatus};
use cowbot_core::task::{Task, TaskStatus};
use cowbot_llm::MockLlmProvider;
use serde_json::json;

#[tokio::test]
async fn a_local_client_creates_lists_and_retires_an_integration() {
    let store = Store::connect_in_memory().await.unwrap();
    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();

    let created = client
        .create_integration(&NewIntegrationRequest {
            kind: IntegrationKind::Slack,
            label: "Support bot".into(),
            config: json!({ "bot_token": "xoxb-secret" }),
        })
        .await
        .unwrap();
    assert_eq!(created.label, "Support bot");
    // A local workspace starts no integration, so it must not claim it can.
    assert!(!created.supported);

    let listed = client.list_integrations().await.unwrap();
    assert_eq!(listed.len(), 1);

    client.revoke_integration(&created.id).await.unwrap();
    let listed = client.list_integrations().await.unwrap();
    assert!(listed[0].revoked_at.is_some());
}

#[tokio::test]
async fn a_local_client_refuses_a_configuration_that_is_not_an_object() {
    let store = Store::connect_in_memory().await.unwrap();
    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();

    let error = client
        .create_integration(&NewIntegrationRequest {
            kind: IntegrationKind::Telegram,
            label: "Bot".into(),
            config: json!("not an object"),
        })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("JSON object"));
}

#[tokio::test]
async fn a_local_client_binds_and_unbinds_a_conversation() {
    let store = Store::connect_in_memory().await.unwrap();
    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();
    let workspace_id = client.session().await.unwrap().workspace.id;
    let channel = client.create_channel("support", "").await.unwrap();

    let integration = client
        .create_integration(&NewIntegrationRequest {
            kind: IntegrationKind::Mattermost,
            label: "Bot".into(),
            config: json!({}),
        })
        .await
        .unwrap();

    let binding = client
        .bind_integration_channel(
            &integration.id,
            &NewBinding {
                external_id: "town-square".into(),
                channel_id: channel.id.clone(),
                agent_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(binding.external_id, "town-square");
    assert_eq!(binding.channel_id, channel.id);

    let listed = client
        .list_integration_bindings(&integration.id)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);

    client
        .unbind_integration_channel(&integration.id, "town-square")
        .await
        .unwrap();
    assert!(client
        .list_integration_bindings(&integration.id)
        .await
        .unwrap()
        .is_empty());
    let _ = workspace_id;
}

#[tokio::test]
async fn a_local_client_manages_a_bindings_asker_list() {
    let store = Store::connect_in_memory().await.unwrap();
    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();
    let workspace_id = client.session.workspace.id.clone();
    let integration = client
        .create_integration(&NewIntegrationRequest {
            kind: IntegrationKind::Slack,
            label: "Bot".into(),
            config: json!({ "bot_token": "xoxb-secret" }),
        })
        .await
        .unwrap();
    let channel = client.create_channel("support", "").await.unwrap();
    let binding = client
        .bind_integration_channel(
            &integration.id,
            &NewBinding {
                external_id: "C024".into(),
                channel_id: channel.id.clone(),
                agent_id: None,
            },
        )
        .await
        .unwrap();
    // The owner is listed first and is the only default asker.
    assert_eq!(binding.askers.len(), 1);
    assert!(binding.askers[0].owner);
    assert_eq!(binding.askers[0].user_id, client.session.user.id);

    // A second member can be added and removed.
    let member = cowbot_core::identity::User::new("Grace", "grace@example.test", "");
    client.store.create_user(&member).await.unwrap();
    client
        .store
        .add_member(&cowbot_core::identity::Membership::new(
            member.id.clone(),
            workspace_id,
            cowbot_core::identity::Role::Member,
        ))
        .await
        .unwrap();
    let listed = client
        .add_integration_asker(&integration.id, "C024", &member.id)
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);
    let grace = listed
        .iter()
        .find(|asker| asker.user_id == member.id)
        .expect("the added asker is listed");
    assert_eq!(grace.name, "Grace");
    assert!(!grace.owner);

    // The owner cannot be removed.
    let error = client
        .remove_integration_asker(&integration.id, "C024", &client.session.user.id)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("owner"), "{error}");

    let listed = client
        .remove_integration_asker(&integration.id, "C024", &member.id)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].owner);
}

#[tokio::test]
async fn a_local_client_refuses_to_bind_another_workspaces_channel() {
    let store = Store::connect_in_memory().await.unwrap();
    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();

    let other = cowbot_core::identity::Workspace::new("Other");
    client.store.create_workspace(&other).await.unwrap();
    let foreign = Channel::new("theirs", "");
    client
        .store
        .create_channel(&other.id, &foreign)
        .await
        .unwrap();

    let integration = client
        .create_integration(&NewIntegrationRequest {
            kind: IntegrationKind::Feishu,
            label: "Bot".into(),
            config: json!({}),
        })
        .await
        .unwrap();

    let error = client
        .bind_integration_channel(
            &integration.id,
            &NewBinding {
                external_id: "oc_123".into(),
                channel_id: foreign.id,
                agent_id: None,
            },
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("channel was not found"),
        "{error}"
    );
}

#[tokio::test]
async fn initialize_expires_orphaned_approvals() {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let context = bootstrap_local(&store).await.unwrap();
    let task = Task::new("Pending approval", "Output");
    store
        .create_task(&context.workspace.id, None, &task)
        .await
        .unwrap();
    let approval = Approval::new(task.id.clone(), "call-1");
    store.create_approval(&approval).await.unwrap();

    let client = LocalClient::initialize(store.clone(), EventBus::default_bus())
        .await
        .unwrap();

    assert!(store
        .list_pending_approvals(&task.id)
        .await
        .unwrap()
        .is_empty());
    let stored = store.get_approval(&approval.id).await.unwrap().unwrap();
    assert_eq!(stored.status, ApprovalStatus::Expired);
    assert_eq!(client.session().await.unwrap().user.name, "Local Owner");
}

#[tokio::test]
async fn client_lists_and_decides_pending_approvals() {
    let store = Store::connect_in_memory().await.unwrap();
    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();
    let workspace_id = client.session().await.unwrap().workspace.id;
    let task = Task::new("Approval task", "Output");
    client
        .store
        .create_task(&workspace_id, None, &task)
        .await
        .unwrap();
    let approval = Approval::new(task.id.clone(), "call-1");
    client.store.create_approval(&approval).await.unwrap();

    let pending = client.pending_approvals().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, approval.id);

    let decided = client.decide_approval(&approval.id, true).await.unwrap();
    assert_eq!(decided.status, ApprovalStatus::Approved);
    assert_eq!(
        decided.decided_by,
        Some(client.session().await.unwrap().user.id.0)
    );
    assert!(client.pending_approvals().await.unwrap().is_empty());
}

#[tokio::test]
async fn client_reads_run_and_audit_history() {
    let store = Store::connect_in_memory().await.unwrap();
    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();
    let session = client.session().await.unwrap();
    let workspace_id = session.workspace.id;
    let agent = AgentId::new("agent-1");

    let task = Task::new("History task", "Output");
    client
        .store
        .create_task(&workspace_id, None, &task)
        .await
        .unwrap();
    let assignment = Assignment::new_root(
        task.id.clone(),
        AssignmentOrigin::User,
        AssignmentRequester::User(session.user.id.0.clone()),
        agent.clone(),
        AssignmentMode::Work,
        ReplyMode::Resume,
        ApprovalLevel::Ask,
    );
    client.store.create_assignment(&assignment).await.unwrap();

    let run = Run::new(task.id.clone(), agent);
    client.store.create_run(&run).await.unwrap();
    client
        .store
        .update_run_status(&run.id, RunStatus::Completed, None)
        .await
        .unwrap();

    let mut record = ToolCallRecord::new(
        run.id.clone(),
        "read_file",
        json!({ "path": "src/main.rs" }),
    );
    record.result = Some(json!({ "success": true, "output": "ok" }));
    client.store.record_tool_call(&record).await.unwrap();

    client
        .store
        .append_audit_event(&AuditEvent::new(
            workspace_id.clone(),
            "system",
            "test.action",
            "target",
        ))
        .await
        .unwrap();

    let runs = client.list_runs(&task.id).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, RunStatus::Completed);
    assert_eq!(client.get_run(&run.id).await.unwrap().unwrap().id, run.id);

    let calls = client.list_tool_calls(&run.id).await.unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, record.id);

    let events = client.list_assignment_events(&assignment.id).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, AssignmentEventKind::Enqueued);

    let audit = client.list_audit_events(10, None).await.unwrap();
    assert!(audit.iter().any(|event| event.action == "test.action"));
}

#[tokio::test]
async fn workspace_package_round_trips_into_a_new_database() {
    let client = LocalClient::open_in_memory().await.unwrap();
    client.create_channel("general", "General").await.unwrap();
    let bytes = client.export_workspace().await.unwrap();

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("imported.db");
    let (imported, summary) = LocalClient::create_from_package(&path, &bytes)
        .await
        .unwrap();

    assert_eq!(summary.channels, 1);
    assert!(summary.workspace_name.ends_with("(imported)"));

    let session = imported.session().await.unwrap();
    assert_eq!(session.workspace.id.0, summary.workspace_id);
    assert_eq!(session.workspace.name, summary.workspace_name);

    let channels = imported.list_channels().await.unwrap();
    assert!(channels.iter().any(|channel| channel.name == "general"));
}

#[tokio::test]
async fn update_agent_roundtrips_through_the_client() {
    let client = LocalClient::open_in_memory().await.unwrap();
    let added = client
        .instantiate_agents("builtin-general-assistant")
        .await
        .unwrap();
    let agent = added.first().unwrap();

    let updated = client
        .update_agent(&AgentUpdate {
            id: agent.id.clone(),
            name: "chief".to_string(),
            role: "Chief of Staff".to_string(),
            tools: vec!["read_file".to_string()],
            avatar: None,
        })
        .await
        .unwrap();
    assert_eq!(updated.name, "chief");

    let channels = client.list_channels().await.unwrap();
    assert!(channels.iter().any(|channel| {
        channel.agent_id.as_ref() == Some(&agent.id) && channel.name == "chief"
    }));
}

#[tokio::test]
async fn a_local_workspace_reports_its_one_person_and_no_invitations() {
    let client = LocalClient::open_in_memory().await.unwrap();

    let session = client.session().await.unwrap();
    assert_eq!(session.role, Role::Owner);
    assert_eq!(
        session.grantable_roles,
        vec![Role::Owner, Role::Admin, Role::Member]
    );

    // The membership row bootstrap wrote is a real answer, not an empty
    // list: there is a person here, and the screen may say so.
    let members = client.list_members().await.unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].role, Role::Owner);
    assert_eq!(members[0].email, "local@cowbot.local");

    // No invitations is true; minting one is not something to pretend.
    assert!(client.list_invites().await.unwrap().is_empty());
    let error = client
        .create_invite(Role::Member)
        .await
        .expect_err("a local workspace has no server to invite into");
    assert!(
        error.to_string().contains("server workspace"),
        "got {error}"
    );
    let error = client
        .set_member_role(&members[0].user_id, Role::Admin)
        .await
        .expect_err("the one member is already the owner");
    assert!(
        error.to_string().contains("no roles or removals"),
        "got {error}"
    );
}

#[tokio::test]
async fn channel_management_roundtrips_through_the_client() {
    let client = LocalClient::open_in_memory().await.unwrap();
    let channel = client.create_channel("general", "").await.unwrap();
    assert!(!channel.pinned);

    let renamed = client
        .rename_channel(&channel.id, "ops", "Operations")
        .await
        .unwrap();
    assert_eq!(renamed.name, "ops");
    assert_eq!(renamed.topic, "Operations");

    let pinned = client.set_channel_pinned(&channel.id, true).await.unwrap();
    assert!(pinned.pinned);

    client.post_message(&channel.id, "hello").await.unwrap();
    assert_eq!(client.clear_channel_messages(&channel.id).await.unwrap(), 1);

    client.delete_channel(&channel.id).await.unwrap();
    assert!(client.list_channels().await.unwrap().is_empty());
}

#[tokio::test]
async fn ensure_main_agent_creates_cowbot_with_a_direct_conversation() {
    let client = LocalClient::open_in_memory().await.unwrap();

    let added = client.ensure_main_agent().await.unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].name, "CowBot");

    let channels = client.list_channels().await.unwrap();
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0].agent_id.as_ref(), Some(&added[0].id));

    assert!(client.ensure_main_agent().await.unwrap().is_empty());
    assert_eq!(client.list_agents().await.unwrap().len(), 1);
}

#[tokio::test]
async fn ensure_agent_channels_provisions_one_conversation_per_agent() {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let context = bootstrap_local(&store).await.unwrap();
    let agent = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
    store
        .upsert_agent(&context.workspace.id, &agent)
        .await
        .unwrap();

    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();

    let channels = client.ensure_agent_channels().await.unwrap();
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0].agent_id.as_ref(), Some(&agent.id));

    let again = client.ensure_agent_channels().await.unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].id, channels[0].id);
}

#[tokio::test]
async fn worktree_operations_roundtrip_through_the_client() {
    use cowbot_core::worktree::WorktreeStatus;

    let client = LocalClient::open_in_memory().await.unwrap();
    let workspace_id = client.session().await.unwrap().workspace.id;

    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    // Never sign: this repository is a throwaway, and a hardware-backed
    // signing key is another machine's business.
    git(&["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "initial\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "initial"]);

    let task = Task::new("Client worktree", "Output");
    client
        .store
        .create_task(&workspace_id, None, &task)
        .await
        .unwrap();

    let requested = client
        .request_worktree(&task.id, "project-1", repo.to_str().unwrap(), "main")
        .await
        .unwrap();
    assert_eq!(requested.status, WorktreeStatus::Requested);

    let ready = client.prepare_worktree(&task.id).await.unwrap();
    assert_eq!(ready.status, WorktreeStatus::Ready);
    assert_eq!(
        client
            .task_worktree(&task.id)
            .await
            .unwrap()
            .unwrap()
            .branch,
        ready.branch
    );

    let diff = client.worktree_diff(&task.id).await.unwrap();
    assert!(diff.status.is_empty());
    assert!(!diff.truncated);
    assert_eq!(client.list_worktrees().await.unwrap().len(), 1);

    let removed = client.discard_worktree(&task.id).await.unwrap();
    assert_eq!(removed.status, WorktreeStatus::Removed);
    assert!(!std::path::Path::new(&ready.worktree_path).exists());
}

#[tokio::test]
async fn new_workspace_databases_use_the_requested_name() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("team.db");

    let client = LocalClient::create_workspace_database(&path, "Team Workspace")
        .await
        .unwrap();
    let session = client.session().await.unwrap();

    assert_eq!(session.workspace.name, "Team Workspace");
    assert_eq!(session.user.name, "Local Owner");
    assert!(client.list_channels().await.unwrap().is_empty());
    assert!(LocalClient::create_workspace_database(&path, "  ")
        .await
        .is_err());
}

#[tokio::test]
async fn conversation_operations_roundtrip_through_the_client() {
    let client = LocalClient::open_in_memory().await.unwrap();
    let added = client
        .instantiate_agents("builtin-general-assistant")
        .await
        .unwrap();
    let agent = added.first().unwrap();

    let channel = client
        .create_conversation(&NewConversation::single(
            Some("Design review".to_string()),
            agent.id.clone(),
            Some("provider-1".to_string()),
            "mock-model",
        ))
        .await
        .unwrap();
    assert_eq!(
        channel.kind,
        cowbot_core::conversation::ChannelKind::Conversation
    );
    assert_eq!(
        client.get_channel(&channel.id).await.unwrap().unwrap().kind,
        cowbot_core::conversation::ChannelKind::Conversation
    );

    let settings = client.conversation_settings(&channel.id).await.unwrap();
    assert_eq!(settings.model, "mock-model");
    assert_eq!(settings.provider_id.as_deref(), Some("provider-1"));
    assert!(!settings.auto_compact);

    let updated = client
        .update_conversation_settings(
            &channel.id,
            &cowbot_core::conversation::ConversationSettingsUpdate {
                auto_compact: Some(true),
                compact_threshold: Some(70),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(updated.auto_compact);
    assert_eq!(updated.compact_threshold, 70);

    let message = client
        .post_message(&channel.id, "hello there")
        .await
        .unwrap();
    let report = client
        .reply_to_mentions(
            &channel.id,
            &message,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            ChannelTurnOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(report.agents, vec![agent.id.clone()]);

    let context = client.conversation_context(&channel.id).await.unwrap();
    assert_eq!(context.agent_id, agent.id);
    assert_eq!(context.projection.active_entries, 2);
    assert!(context.projection.total_tokens() > 0);

    let cleared = client
        .clear_conversation_context(&channel.id)
        .await
        .unwrap();
    assert!(cleared >= 2);
    let context = client.conversation_context(&channel.id).await.unwrap();
    assert_eq!(context.projection.active_entries, 0);
}

#[tokio::test]
async fn group_conversations_roundtrip_through_the_client() {
    let client = LocalClient::open_in_memory().await.unwrap();
    let agents = client
        .instantiate_agents("builtin-software-team")
        .await
        .unwrap();
    assert!(
        agents.len() >= 2,
        "the software team template needs two agents"
    );
    let participants = vec![agents[0].id.clone(), agents[1].id.clone()];

    let channel = client
        .create_conversation(&NewConversation {
            title: Some("Build crew".to_string()),
            agent_ids: participants.clone(),
            provider_id: Some("provider-1".to_string()),
            model: "mock-model".to_string(),
            router_enabled: false,
            default_responder: Some(participants[1].clone()),
            worktree_project_id: None,
        })
        .await
        .unwrap();
    assert!(channel.is_conversation());

    let settings = client.conversation_settings(&channel.id).await.unwrap();
    assert_eq!(settings.mode, ConversationMode::Group);
    assert_eq!(settings.default_responder.as_ref(), Some(&participants[1]));

    let stored = client
        .list_conversation_participants(&channel.id)
        .await
        .unwrap();
    assert_eq!(
        stored
            .iter()
            .map(|participant| participant.agent_id.clone())
            .collect::<Vec<_>>(),
        participants
    );
    assert_eq!(
        stored
            .iter()
            .map(|participant| participant.position)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );

    let summaries = client.list_conversation_summaries().await.unwrap();
    let summary = summaries
        .iter()
        .find(|summary| summary.channel.id == channel.id)
        .expect("the group conversation is summarized");
    assert_eq!(summary.participants.len(), 2);
    assert_eq!(summary.settings.mode, ConversationMode::Group);

    let message = client
        .post_message(&channel.id, "@team status")
        .await
        .unwrap();
    let report = client
        .reply_to_mentions(
            &channel.id,
            &message,
            Arc::new(MockLlmProvider::echo()),
            ToolRegistry::new(),
            "mock-model",
            ChannelTurnOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(report.agents.len(), 2);
    assert_eq!(report.route, Some(RouteSource::Mention));

    let turns = client
        .list_conversation_turns(&channel.id, 10)
        .await
        .unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].message_id, message.id);
    assert_eq!(turns[0].source, RouteSource::Mention);

    let cleared = client
        .clear_conversation_participant_context(&channel.id, &participants[0])
        .await
        .unwrap();
    assert!(cleared > 0);
    let cleared_branch = client
        .store
        .list_context_entries(&channel.id, &participants[0])
        .await
        .unwrap();
    assert!(cleared_branch.iter().all(|entry| entry.excluded));
    let other_branch = client
        .store
        .list_context_entries(&channel.id, &participants[1])
        .await
        .unwrap();
    assert!(other_branch.iter().any(|entry| !entry.excluded));
}

#[tokio::test]
async fn run_existing_task_uses_its_assignee_and_captures_the_plan() {
    let store = Store::connect_in_memory().await.unwrap();
    let client = LocalClient::initialize(store, EventBus::default_bus())
        .await
        .unwrap();
    let session = client.session().await.unwrap();
    let workspace_id = session.workspace.id;
    let user_id = session.user.id.0;
    let profile = AgentProfile::new("Tester", "Engineer", "Ship", "Terse");
    client
        .store
        .upsert_agent(&workspace_id, &profile)
        .await
        .unwrap();

    let task = Task::new("Do the work", "Output").assign_to(profile.id.clone());
    client
        .store
        .create_task(&workspace_id, None, &task)
        .await
        .unwrap();
    let output = client
        .run_existing_task(
            &task,
            AgentInstance::new(
                profile.clone(),
                Arc::new(MockLlmProvider::echo()),
                ToolRegistry::new(),
                "mock-model",
            ),
            CrewRunOptions {
                approval_level: ApprovalLevel::Ask,
                ..CrewRunOptions::default()
            },
        )
        .await
        .unwrap();
    assert!(output.starts_with("Mock response to:"));
    let completed = client.store.get_task(&task.id).await.unwrap().unwrap();
    assert!(matches!(completed.status, TaskStatus::Completed { .. }));

    let plan_task = Task::new("Plan the work", "A plan").assign_to(profile.id.clone());
    client
        .store
        .create_task(&workspace_id, None, &plan_task)
        .await
        .unwrap();
    let queued = Assignment::new_root(
        plan_task.id.clone(),
        AssignmentOrigin::User,
        AssignmentRequester::User(user_id),
        profile.id.clone(),
        AssignmentMode::Work,
        ReplyMode::Resume,
        ApprovalLevel::Ask,
    );
    client.store.create_assignment(&queued).await.unwrap();
    client
        .run_existing_task(
            &plan_task,
            AgentInstance::new(
                profile,
                Arc::new(MockLlmProvider::echo()),
                ToolRegistry::new(),
                "mock-model",
            ),
            CrewRunOptions {
                approval_level: ApprovalLevel::PlanOnly,
                capture_plan_task: Some(plan_task.id.clone()),
                ..CrewRunOptions::default()
            },
        )
        .await
        .unwrap();
    let planned = client.store.get_task(&plan_task.id).await.unwrap().unwrap();
    assert!(planned.plan.is_some());
    assert!(!planned.plan_approved);
    let updated = client
        .store
        .get_assignment(&queued.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.approval_level, ApprovalLevel::PlanOnly);
}

#[tokio::test]
async fn desktop_config_feeds_worktree_options_and_project_resolution() {
    let client = LocalClient::open_in_memory().await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "initial\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "initial"]);
    let repo = repo.canonicalize().unwrap();

    let config_path = root.path().join("config.json");
    let config = serde_json::json!({
        "version": 1,
        "projects": [{
            "id": "project-1",
            "name": "demo",
            "path": repo.to_str().unwrap(),
            "worktree_shared_dirs": ["node_modules"],
            "worktree_setup": "echo setup",
            "worktree_archive": "echo archive",
        }],
    });
    std::fs::write(&config_path, serde_json::to_string(&config).unwrap()).unwrap();
    client.set_worktree_config_path(config_path.clone());

    let options = parse_worktree_options(&config_path, "project-1", repo.to_str().unwrap());
    assert_eq!(options.shared_dirs, vec!["node_modules"]);
    assert_eq!(options.setup.as_deref(), Some("echo setup"));
    assert_eq!(options.archive.as_deref(), Some("echo archive"));
    let missing = parse_worktree_options(&config_path, "other", "/tmp/elsewhere");
    assert!(missing.shared_dirs.is_empty());
    let resolved = client
        .worktrees
        .resolve_project("demo")
        .expect("registered project resolves by name");
    assert_eq!(resolved.project_id, "project-1");
    assert_eq!(resolved.path, repo.to_str().unwrap());
    assert_eq!(resolved.base_branch, "main");
    assert!(client.worktrees.resolve_project("missing").is_none());

    // The status comment setter forwards through the Client trait.
    let workspace_id = client.session().await.unwrap().workspace.id;
    let task = Task::new("Comment worktree", "Output");
    client
        .store
        .create_task(&workspace_id, None, &task)
        .await
        .unwrap();
    client
        .request_worktree(&task.id, "project-1", repo.to_str().unwrap(), "main")
        .await
        .unwrap();
    client.prepare_worktree(&task.id).await.unwrap();
    let updated = client
        .set_worktree_status_comment(&task.id, "in-review")
        .await
        .unwrap();
    assert_eq!(updated.status_comment.as_deref(), Some("in-review"));
}
