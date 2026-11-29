use chrono::{Duration as ChronoDuration, Utc};
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::{Approval, ApprovalLevel, BypassCritical, WorkspacePolicy};
use cowbot_core::assignment::{
    Assignment, AssignmentMode, AssignmentOrigin, AssignmentRequester, ReplyMode,
};
use cowbot_core::audit::AuditEvent;
use cowbot_core::channel::{Channel, ChannelMessage, Sender};
use cowbot_core::identity::{
    ApiToken, Invite, Membership, Role, Session, User, Workspace, WorkspaceId,
};
use cowbot_core::run::{Run, RunStatus, ToolCallRecord};
use cowbot_core::task::{Task, TaskStatus};
use cowbot_core::template::{Template, TemplateKind};
use cowbot_store::Store;
use serde_json::json;

async fn test_store() -> Store {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    store
}

async fn seed_workspace(store: &Store) -> (User, Workspace) {
    let user = User::new("Alice", "alice@example.com", "argon2-hash");
    let workspace = Workspace::new("Research Lab");
    store.create_user(&user).await.unwrap();
    store.create_workspace(&workspace).await.unwrap();
    store
        .add_member(&Membership::new(
            user.id.clone(),
            workspace.id.clone(),
            Role::Owner,
        ))
        .await
        .unwrap();
    (user, workspace)
}

#[tokio::test]
async fn identity_and_workspace_roundtrip() {
    let store = test_store().await;
    let (user, workspace) = seed_workspace(&store).await;

    let loaded = store.get_user(&user.id).await.unwrap().unwrap();
    assert_eq!(loaded.email, "alice@example.com");

    let by_email = store
        .get_user_by_email("alice@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(by_email.id, user.id);

    let membership = store
        .get_membership(&user.id, &workspace.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(membership.role, Role::Owner);

    let members = store.list_members(&workspace.id).await.unwrap();
    assert_eq!(members.len(), 1);

    let token_hash = "session-token-hash";
    let session = Session::new(
        user.id.clone(),
        token_hash,
        chrono::Utc::now() + chrono::Duration::hours(1),
    );
    store.create_session(&session).await.unwrap();
    let loaded_session = store
        .get_session_by_token_hash(token_hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded_session.user_id, user.id);
    store.delete_session(&session.id).await.unwrap();
    assert!(store
        .get_session_by_token_hash(token_hash)
        .await
        .unwrap()
        .is_none());

    let api_token = ApiToken::new(
        user.id.clone(),
        workspace.id.clone(),
        "api-token-hash",
        vec!["tasks:read".to_string()],
    );
    store.create_api_token(&api_token).await.unwrap();
    let loaded_token = store
        .get_api_token_by_hash("api-token-hash")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded_token.scopes, vec!["tasks:read"]);
    store.revoke_api_token(&api_token.id).await.unwrap();
    let revoked_token = store
        .get_api_token_by_hash("api-token-hash")
        .await
        .unwrap()
        .unwrap();
    assert!(revoked_token.revoked_at.is_some());

    let invite = Invite::new(
        workspace.id.clone(),
        "invite-token-hash",
        Role::Member,
        chrono::Utc::now() + chrono::Duration::days(1),
    );
    store.create_invite(&invite).await.unwrap();
    let loaded_invite = store
        .find_invite_by_token_hash("invite-token-hash")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded_invite.role, Role::Member);
    store.delete_invite(&invite.id).await.unwrap();
}

#[tokio::test]
async fn collaboration_roundtrip() {
    let store = test_store().await;
    let (user, workspace) = seed_workspace(&store).await;

    let channel = Channel::new("general", "Team coordination");
    store.create_channel(&workspace.id, &channel).await.unwrap();

    let user_message = ChannelMessage::new(
        channel.id.clone(),
        Sender::User(user.id.0.clone()),
        "Start the task",
    );
    store.append_message(&user_message).await.unwrap();

    let agent_message = ChannelMessage::new(
        channel.id.clone(),
        Sender::Agent(AgentId::new("agent-1")),
        "Working on it",
    )
    .with_thread(user_message.id.clone());
    store.append_message(&agent_message).await.unwrap();

    let messages = store.list_messages(&channel.id, 10).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert!(matches!(messages[0].sender, Sender::User(_)));
    assert!(matches!(messages[1].sender, Sender::Agent(_)));
    assert_eq!(messages[1].thread_id, Some(user_message.id.clone()));

    let loaded = store.get_message(&agent_message.id).await.unwrap().unwrap();
    assert_eq!(loaded.content, "Working on it");

    let channels = store.list_channels(&workspace.id).await.unwrap();
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0].name, "general");
}

#[tokio::test]
async fn channel_management_roundtrip() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;

    let channel = Channel::new("general", "Team coordination");
    store.create_channel(&workspace.id, &channel).await.unwrap();

    assert!(store
        .channel_name_taken(&workspace.id, "GENERAL", None)
        .await
        .unwrap());
    assert!(!store
        .channel_name_taken(&workspace.id, "GENERAL", Some(&channel.id))
        .await
        .unwrap());

    store.set_channel_pinned(&channel.id, true).await.unwrap();
    let pinned = store.get_channel(&channel.id).await.unwrap().unwrap();
    assert!(pinned.pinned);

    store
        .rename_channel(&channel.id, "ops", "Operations")
        .await
        .unwrap();
    let renamed = store.get_channel(&channel.id).await.unwrap().unwrap();
    assert_eq!(renamed.name, "ops");
    assert_eq!(renamed.topic, "Operations");
    assert!(renamed.pinned);
    assert!(store
        .channel_name_taken(&workspace.id, "ops", None)
        .await
        .unwrap());
    assert!(!store
        .channel_name_taken(&workspace.id, "ops", Some(&channel.id))
        .await
        .unwrap());

    let message = ChannelMessage::new(channel.id.clone(), Sender::System, "hello");
    store.append_message(&message).await.unwrap();
    assert_eq!(store.clear_channel_messages(&channel.id).await.unwrap(), 1);
    assert!(store
        .list_messages(&channel.id, 10)
        .await
        .unwrap()
        .is_empty());

    store.append_message(&message).await.unwrap();
    store.delete_channel(&channel.id).await.unwrap();
    assert!(store.get_channel(&channel.id).await.unwrap().is_none());
    // Channel deletion cascades to messages.
    assert!(store
        .list_messages(&channel.id, 10)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn direct_channels_are_unique_per_agent() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;
    let agent = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
    store.upsert_agent(&workspace.id, &agent).await.unwrap();

    let channel = Channel::direct(&agent, "Architect");
    store.create_channel(&workspace.id, &channel).await.unwrap();

    let loaded = store
        .get_channel_for_agent(&workspace.id, &agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded.id, channel.id);
    assert_eq!(loaded.agent_id.as_ref(), Some(&agent.id));

    let duplicate = Channel::direct(&agent, "Architect");
    assert!(store
        .create_channel(&workspace.id, &duplicate)
        .await
        .is_err());
}

#[tokio::test]
async fn list_messages_returns_the_latest_window_in_chronological_order() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;

    let channel = Channel::new("general", "Team coordination");
    store.create_channel(&workspace.id, &channel).await.unwrap();

    let base = Utc::now();
    let mut sent = Vec::new();
    for index in 0..3 {
        let mut message = ChannelMessage::new(
            channel.id.clone(),
            Sender::System,
            format!("message {index}"),
        );
        message.created_at = base + ChronoDuration::seconds(index);
        store.append_message(&message).await.unwrap();
        sent.push(message);
    }

    let messages = store.list_messages(&channel.id, 2).await.unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].id, sent[1].id);
    assert_eq!(messages[1].id, sent[2].id);
}

#[tokio::test]
async fn agents_and_templates_roundtrip() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;

    let mut agent = cowbot_core::agent::AgentProfile::new(
        "Cow-Coder",
        "Senior Engineer",
        "Write and verify code",
        "Pragmatic and test-driven",
    )
    .with_model("gpt-4o")
    .with_tool("execute_code")
    .with_tool("read_file");
    agent.max_iterations = 20;
    store.upsert_agent(&workspace.id, &agent).await.unwrap();

    let loaded = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(loaded.model.as_deref(), Some("gpt-4o"));
    assert_eq!(loaded.tools, vec!["execute_code", "read_file"]);
    assert_eq!(loaded.max_iterations, 20);

    agent.name = "Cow-Coder v2".to_string();
    store.upsert_agent(&workspace.id, &agent).await.unwrap();
    let loaded = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(loaded.name, "Cow-Coder v2");

    let agents = store.list_agents(&workspace.id).await.unwrap();
    assert_eq!(agents.len(), 1);

    let mut template = Template::new(
        TemplateKind::Agent,
        "Reviewer",
        json!({ "role": "reviewer", "tools": ["read_file"] }),
    );
    template.description = "Code review agent".to_string();
    store
        .upsert_template(&workspace.id, &template)
        .await
        .unwrap();

    let loaded_template = store
        .get_template(&workspace.id, &template.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded_template.kind, TemplateKind::Agent);
    assert_eq!(loaded_template.payload["role"], "reviewer");

    let templates = store
        .list_templates(&workspace.id, Some(TemplateKind::Agent))
        .await
        .unwrap();
    assert_eq!(templates.len(), 1);

    store
        .delete_template(&workspace.id, &template.id)
        .await
        .unwrap();
    assert!(store
        .get_template(&workspace.id, &template.id)
        .await
        .unwrap()
        .is_none());

    store.delete_agent(&agent.id).await.unwrap();
    assert!(store.get_agent(&agent.id).await.unwrap().is_none());
}

#[tokio::test]
async fn an_agent_id_cannot_move_a_row_between_workspaces() {
    let store = test_store().await;
    let (_user, mine) = seed_workspace(&store).await;
    let other = Workspace::new("Someone Else");
    store.create_workspace(&other).await.unwrap();

    let mut agent = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
    store.upsert_agent(&mine.id, &agent).await.unwrap();

    // The same id, offered as if it belonged to the other workspace with a
    // different profile, must not write anything anywhere.
    agent.name = "Captured".to_string();
    let written = store.upsert_agent(&other.id, &agent).await.unwrap();
    assert!(!written, "a foreign agent id must not be written");

    let stored = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stored.name, "Planner");
    assert!(store.agent_in_workspace(&agent.id, &mine.id).await.unwrap());
    assert!(!store
        .agent_in_workspace(&agent.id, &other.id)
        .await
        .unwrap());

    // Updating inside its own workspace still works and reports the write.
    let mut renamed = stored;
    renamed.name = "Chief".to_string();
    assert!(store.upsert_agent(&mine.id, &renamed).await.unwrap());
    let stored = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stored.name, "Chief");
}

#[tokio::test]
async fn tasks_runs_approvals_and_audit_roundtrip() {
    let store = test_store().await;
    let (user, workspace) = seed_workspace(&store).await;
    let channel = Channel::new("engineering", "Engineering work");
    store.create_channel(&workspace.id, &channel).await.unwrap();

    let agent_id = AgentId::new("agent-coder");
    let task = Task::new("Implement login", "Working login endpoint").assign_to(agent_id.clone());
    store
        .create_task(&workspace.id, Some(&channel.id), &task)
        .await
        .unwrap();

    let loaded_task = store.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(loaded_task.description, "Implement login");
    assert_eq!(loaded_task.assigned_agent, Some(agent_id.clone()));

    store
        .update_task_status(
            &task.id,
            &TaskStatus::Completed {
                output: "Login endpoint implemented".to_string(),
            },
        )
        .await
        .unwrap();
    let completed = store.get_task(&task.id).await.unwrap().unwrap();
    assert!(matches!(completed.status, TaskStatus::Completed { .. }));

    let profile = AgentProfile::new("Crew Planner", "Architect", "Plan", "Careful");
    let run = Run::new(task.id.clone(), agent_id.clone()).with_agent_profile(profile.clone());
    store.create_run(&run).await.unwrap();
    store
        .update_run_status(&run.id, RunStatus::Completed, Some(chrono::Utc::now()))
        .await
        .unwrap();
    let loaded_run = store.get_run(&run.id).await.unwrap().unwrap();
    assert_eq!(loaded_run.status, RunStatus::Completed);
    assert!(loaded_run.finished_at.is_some());
    let snapshot = loaded_run
        .agent_profile
        .expect("the executing profile is stored with the run");
    assert_eq!(snapshot.id, profile.id);
    assert_eq!(snapshot.name, "Crew Planner");
    assert_eq!(snapshot.role, "Architect");
    assert_eq!(store.list_runs(&task.id).await.unwrap().len(), 1);

    let tool_call = ToolCallRecord::new(
        run.id.clone(),
        "execute_code",
        json!({ "command": "cargo test" }),
    );
    store.record_tool_call(&tool_call).await.unwrap();
    store
        .update_tool_call_result(
            &tool_call.id,
            &json!({ "success": true, "output": "ok" }),
            Some(&user.id.0),
        )
        .await
        .unwrap();
    let tool_calls = store.list_tool_calls(&run.id).await.unwrap();
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(
        tool_calls[0].approved_by.as_deref(),
        Some(user.id.0.as_str())
    );

    let approval = Approval::new(task.id.clone(), tool_call.id.clone());
    store.create_approval(&approval).await.unwrap();
    let pending = store.list_pending_approvals(&task.id).await.unwrap();
    assert_eq!(pending.len(), 1);
    store
        .decide_approval(
            &approval.id,
            cowbot_core::approval::ApprovalStatus::Approved,
            &user.id.0,
        )
        .await
        .unwrap();
    let decided = store.get_approval(&approval.id).await.unwrap().unwrap();
    assert_eq!(
        decided.status,
        cowbot_core::approval::ApprovalStatus::Approved
    );
    assert_eq!(decided.decided_by.as_deref(), Some(user.id.0.as_str()));

    let workspace_id: WorkspaceId = workspace.id.clone();
    let event = AuditEvent::new(
        workspace_id.clone(),
        user.id.0.clone(),
        "approval.approved",
        approval.id.0.clone(),
    );
    store.append_audit_event(&event).await.unwrap();
    let events = store.list_audit_events(&workspace_id, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].action, "approval.approved");
}

#[tokio::test]
async fn update_user_changes_name_and_email() {
    let store = test_store().await;
    let (user, _workspace) = seed_workspace(&store).await;

    store
        .update_user(&user.id, "Alice Cooper", "alice.cooper@example.com", "")
        .await
        .unwrap();

    let updated = store.get_user(&user.id).await.unwrap().unwrap();
    assert_eq!(updated.name, "Alice Cooper");
    assert_eq!(updated.email, "alice.cooper@example.com");
    assert_eq!(updated.password_hash, user.password_hash);
}

#[tokio::test]
async fn task_title_and_archive_roundtrip() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;

    let task = Task::new("First line\nSecond line", "Output").with_title("Short title");
    store.create_task(&workspace.id, None, &task).await.unwrap();

    let loaded = store.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(loaded.title, "Short title");
    assert!(!loaded.archived);

    store.set_task_archived(&task.id, true).await.unwrap();
    let archived = store.get_task(&task.id).await.unwrap().unwrap();
    assert!(archived.archived);

    store.set_task_archived(&task.id, false).await.unwrap();
    let restored = store.get_task(&task.id).await.unwrap().unwrap();
    assert!(!restored.archived);
}

#[tokio::test]
async fn task_plan_roundtrip_and_approval() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;

    let task = Task::new("Plan the change", "A plan");
    store.create_task(&workspace.id, None, &task).await.unwrap();
    let loaded = store.get_task(&task.id).await.unwrap().unwrap();
    assert!(loaded.plan.is_none());
    assert!(!loaded.plan_approved);

    store
        .set_task_plan(&task.id, "1. Inspect\n2. Implement")
        .await
        .unwrap();
    let planned = store.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(planned.plan.as_deref(), Some("1. Inspect\n2. Implement"));
    assert!(!planned.plan_approved);

    store.approve_task_plan(&task.id).await.unwrap();
    let approved = store.get_task(&task.id).await.unwrap().unwrap();
    assert!(approved.plan_approved);

    store.set_task_plan(&task.id, "Revised plan").await.unwrap();
    let revised = store.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(revised.plan.as_deref(), Some("Revised plan"));
    assert!(!revised.plan_approved);
}

#[tokio::test]
async fn run_group_links_and_lists_crew_tasks() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;

    let owner = Task::new("Ship the release", "A release");
    store
        .create_task(&workspace.id, None, &owner)
        .await
        .unwrap();

    let first = Task::new("Plan", "A plan").in_run_group(owner.id.clone());
    let second = Task::new("Implement", "Code").in_run_group(owner.id.clone());
    let unrelated = Task::new("Other work", "Other output");
    for task in [&first, &second, &unrelated] {
        store.create_task(&workspace.id, None, task).await.unwrap();
    }

    let loaded = store.get_task(&first.id).await.unwrap().unwrap();
    assert_eq!(loaded.run_group, Some(owner.id.clone()));
    assert!(store
        .get_task(&owner.id)
        .await
        .unwrap()
        .unwrap()
        .run_group
        .is_none());

    let group = store.list_tasks_by_run_group(&owner.id).await.unwrap();
    assert_eq!(group.len(), 2);
    assert_eq!(group[0].id, first.id);
    assert_eq!(group[1].id, second.id);
    assert!(store
        .list_tasks_by_run_group(&unrelated.id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn run_queries_span_the_owning_and_crew_tasks() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;
    let agent = AgentId::new("agent-1");

    let owner = Task::new("Ship the release", "A release");
    store
        .create_task(&workspace.id, None, &owner)
        .await
        .unwrap();
    let child = Task::new("Implement", "Code").in_run_group(owner.id.clone());
    store
        .create_task(&workspace.id, None, &child)
        .await
        .unwrap();
    let unrelated = Task::new("Other work", "Other output");
    store
        .create_task(&workspace.id, None, &unrelated)
        .await
        .unwrap();

    for task in [&owner, &child, &unrelated] {
        let assignment = Assignment::new_root(
            task.id.clone(),
            AssignmentOrigin::User,
            AssignmentRequester::System,
            agent.clone(),
            AssignmentMode::Work,
            ReplyMode::Resume,
            ApprovalLevel::Ask,
        );
        store.create_assignment(&assignment).await.unwrap();
    }

    let assignments = store.list_assignments_for_run(&owner.id).await.unwrap();
    assert_eq!(assignments.len(), 2);
    assert!(assignments.iter().any(|item| item.task_id == owner.id));
    assert!(assignments.iter().any(|item| item.task_id == child.id));
    assert_eq!(
        store
            .list_assignments_for_run(&unrelated.id)
            .await
            .unwrap()
            .len(),
        1
    );

    let run = Run::new(child.id.clone(), agent);
    store.create_run(&run).await.unwrap();
    let mut older = ToolCallRecord::new(run.id.clone(), "read_file", json!({ "path": "a.rs" }));
    older.created_at = Utc::now() - ChronoDuration::seconds(5);
    store.record_tool_call(&older).await.unwrap();
    let mut newer = ToolCallRecord::new(run.id.clone(), "write_file", json!({ "path": "b.rs" }));
    newer.created_at = Utc::now();
    store.record_tool_call(&newer).await.unwrap();

    let latest = store
        .latest_tool_call_for_task(&owner.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(latest.name, "write_file");
    assert!(store
        .latest_tool_call_for_task(&unrelated.id)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn workspace_policy_defaults_to_allow_and_roundtrips() {
    let store = test_store().await;
    let (_user, workspace) = seed_workspace(&store).await;

    let default = store.get_workspace_policy(&workspace.id).await.unwrap();
    assert_eq!(default.bypass_critical, BypassCritical::Allow);

    store
        .save_workspace_policy(&WorkspacePolicy {
            workspace_id: workspace.id.clone(),
            bypass_critical: BypassCritical::Ask,
        })
        .await
        .unwrap();
    let saved = store.get_workspace_policy(&workspace.id).await.unwrap();
    assert_eq!(saved.bypass_critical, BypassCritical::Ask);

    store
        .save_workspace_policy(&WorkspacePolicy {
            workspace_id: workspace.id.clone(),
            bypass_critical: BypassCritical::Block,
        })
        .await
        .unwrap();
    let updated = store.get_workspace_policy(&workspace.id).await.unwrap();
    assert_eq!(updated.bypass_critical, BypassCritical::Block);
}
