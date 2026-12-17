//! Approval attribution and asker enforcement through the IM shared layer
//! (ADR-0091).
//!
//! These drive the shared approval functions against a real in-memory store: a
//! task asked through a bridge account carries `asked by <name> via <connector>`
//! on the approval card, a requester outside the binding's asker list does not
//! get a card at all, and a decision from an account outside the list is
//! refused even when the account is a workspace administrator.

use std::sync::Arc;

use cowbot_bus::EventBus;
use cowbot_core::agent::AgentProfile;
use cowbot_core::approval::{Approval, ApprovalLevel, ApprovalStatus};
use cowbot_core::assignment::{
    Assignment, AssignmentMode, AssignmentOrigin, AssignmentRequester, ReplyMode,
};
use cowbot_core::channel::Channel;
use cowbot_core::error::CowResult;
use cowbot_core::event::EventPayload;
use cowbot_core::identity::{Membership, Role, User, Workspace, WorkspaceId};
use cowbot_core::integration::{
    IntegrationBinding, IntegrationKind, IntegrationRecord, NewIntegration,
};
use cowbot_core::risk::RiskLevel;
use cowbot_core::task::{AskerAttribution, Task};
use cowbot_integrations::adapter::IntegrationContext;
use cowbot_integrations::approvals::{decide_from_im, prompt_for, Refused};
use cowbot_integrations::model::{ExternalAuthor, Ingested};
use cowbot_integrations::MessageSink;
use cowbot_store::Store;

/// A sink that records nothing: these tests never run an inbound turn.
struct NoSink;

#[async_trait::async_trait]
impl MessageSink for NoSink {
    async fn accept(&self, _message: cowbot_integrations::InboundMessage) -> CowResult<Ingested> {
        Ok(Ingested::Skipped(cowbot_integrations::Skipped::Empty))
    }
}

async fn make_user(store: &Store, id: &str, name: &str, workspace: &WorkspaceId, role: Role) {
    store
        .create_user(&User {
            id: cowbot_core::identity::UserId::new(id),
            name: name.into(),
            email: format!("{id}@example.test"),
            password_hash: String::new(),
            avatar: String::new(),
            created_at: chrono::Utc::now(),
        })
        .await
        .unwrap();
    store
        .add_member(&Membership::new(
            cowbot_core::identity::UserId::new(id),
            workspace.clone(),
            role,
        ))
        .await
        .unwrap();
}

/// A workspace with a bound channel, a task in it, one owner and one bridge
/// principal outside the asker list (`ghost`) plus one listed asker (`grace`).
async fn workspace() -> (Store, IntegrationRecord, WorkspaceId, Task, String, String) {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let workspace = Workspace::new("Team");
    store.create_workspace(&workspace).await.unwrap();
    make_user(&store, "owner-1", "Owner", &workspace.id, Role::Owner).await;
    // A second administrator is not on the binding's asker list.
    make_user(&store, "admin-1", "Admin", &workspace.id, Role::Admin).await;

    let channel = Channel::new("support", "");
    store.create_channel(&workspace.id, &channel).await.unwrap();

    let new = NewIntegration::new(&workspace.id, IntegrationKind::Slack, "Support", "{}");
    store.create_integration(&new).await.unwrap();
    store
        .bind_integration_channel(&IntegrationBinding {
            integration_id: new.id.clone(),
            external_id: "C024".into(),
            channel_id: channel.id.clone(),
            agent_id: None,
        })
        .await
        .unwrap();
    let integration = store.get_integration(&new.id).await.unwrap().unwrap();

    let ghost = IntegrationKind::Slack.bridge_user_id(&new.id, "U-ghost");
    let grace = IntegrationKind::Slack.bridge_user_id(&new.id, "U024");
    make_user(&store, &ghost.0, "Ghost", &workspace.id, Role::Member).await;
    make_user(&store, &grace.0, "Grace", &workspace.id, Role::Member).await;
    store
        .save_integration_principal(&cowbot_core::integration::IntegrationPrincipal {
            integration_id: integration.id.clone(),
            external_id: "U-ghost".into(),
            user_id: ghost.clone(),
            display_name: "Ghost".into(),
        })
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
    store
        .add_integration_asker(&integration.id, "C024", &grace)
        .await
        .unwrap();

    let agent = AgentProfile::new("CowBot", "assistant", "answer", "a test agent");
    store.upsert_agent(&workspace.id, &agent).await.unwrap();
    let task = Task::new("Deploy", "Output")
        .in_channel(channel.id.clone())
        .assign_to(agent.id);
    store
        .create_task(&workspace.id, Some(&channel.id), &task)
        .await
        .unwrap();
    (store, integration, workspace.id, task, ghost.0, grace.0)
}

async fn assign(store: &Store, task: &Task, requester: &str) {
    let assignment = Assignment::new_root(
        task.id.clone(),
        AssignmentOrigin::User,
        AssignmentRequester::User(requester.to_string()),
        task.assigned_agent.clone().unwrap(),
        AssignmentMode::Work,
        ReplyMode::Poll,
        ApprovalLevel::Ask,
    );
    store.create_assignment(&assignment).await.unwrap();
}

fn approval_request(task: &Task) -> EventPayload {
    EventPayload::ApprovalRequested {
        approval: Approval::new(task.id.clone(), "call-1"),
        risk: RiskLevel::High,
        reason: "writes outside the workspace".into(),
        rule: None,
        call: None,
    }
}

fn context(store: &Store, integration: &IntegrationRecord) -> IntegrationContext {
    IntegrationContext {
        store: store.clone(),
        bus: EventBus::default_bus(),
        integration: integration.clone(),
        sink: Arc::new(NoSink),
        attachments_dir: None,
    }
}

fn author(external_id: &str, name: &str) -> ExternalAuthor {
    ExternalAuthor {
        external_id: external_id.into(),
        display_name: name.into(),
        is_bot: false,
    }
}

#[tokio::test]
async fn a_card_for_an_attributed_task_carries_the_attribution_line() {
    let (store, integration, _workspace, task, _ghost, grace) = workspace().await;
    let attribution = AskerAttribution {
        name: "Grace".into(),
        platform: IntegrationKind::Slack,
        user_id: cowbot_core::identity::UserId::new(grace.clone()),
    };
    store
        .set_task_asked_by(&task.id, &attribution)
        .await
        .unwrap();
    assign(&store, &task, &grace).await;

    let (prompt, external) = prompt_for(&store, &integration, &approval_request(&task))
        .await
        .unwrap()
        .expect("the question is posted to the bound conversation");
    assert_eq!(external, "C024");
    assert_eq!(prompt.asked_by, "asked by Grace via Slack");
    assert!(
        prompt.describe().contains("asked by Grace via Slack"),
        "{}",
        prompt.describe()
    );
}

#[tokio::test]
async fn a_prompt_is_not_posted_when_the_requester_is_outside_the_asker_list() {
    let (store, integration, _workspace, task, ghost, _grace) = workspace().await;
    assign(&store, &task, &ghost).await;

    assert!(
        prompt_for(&store, &integration, &approval_request(&task))
            .await
            .unwrap()
            .is_none(),
        "an outside requester's approval card must not be posted to the room"
    );
}

#[tokio::test]
async fn deciding_from_im_refuses_a_non_asker_even_when_they_are_an_administrator() {
    // An administrator is not on this binding's asker list; the list is what
    // says who may steer the room's bot, and the desktop remains where an
    // administrator decides.
    let (store, integration, _workspace, task, ghost, _grace) = workspace().await;
    assign(&store, &task, &ghost).await;
    let approval = Approval::new(task.id.clone(), "call-1");
    store.create_approval(&approval).await.unwrap();
    // The administrator asked for the task through the bridge, so `may_decide`
    // alone would allow it: only the asker list check refuses.
    store
        .add_member(&Membership::new(
            cowbot_core::identity::UserId::new("admin-1"),
            store
                .list_workspaces()
                .await
                .unwrap()
                .first()
                .unwrap()
                .id
                .clone(),
            Role::Admin,
        ))
        .await
        .unwrap();
    let assignments = store.list_assignments_for_task(&task.id).await.unwrap();
    assert_eq!(assignments.len(), 1);

    let ctx = context(&store, &integration);
    let refused = decide_from_im(&ctx, &approval.id.0, true, &author("U-ghost", "Ghost"))
        .await
        .expect_err("a non-asker cannot decide through the room's bot");
    assert!(matches!(refused, Refused::NotAllowed(_)), "{refused:?}");
    let stored = store.get_approval(&approval.id).await.unwrap().unwrap();
    assert_eq!(stored.status, ApprovalStatus::Pending);
}

#[tokio::test]
async fn a_listed_asker_who_requested_the_task_may_decide_from_im() {
    let (store, integration, _workspace, task, _ghost, grace) = workspace().await;
    assign(&store, &task, &grace).await;
    let approval = Approval::new(task.id.clone(), "call-1");
    store.create_approval(&approval).await.unwrap();

    let ctx = context(&store, &integration);
    let decided = decide_from_im(&ctx, &approval.id.0, true, &author("U024", "Grace"))
        .await
        .expect("a listed asker who requested the task may decide");
    assert_eq!(decided.approval.status, ApprovalStatus::Approved);
    assert_eq!(decided.decided_by, "Grace");
}
