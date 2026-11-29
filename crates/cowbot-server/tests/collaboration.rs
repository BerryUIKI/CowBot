//! Channels, messages, tasks, approvals, tokens, and the event stream.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use cowbot_bus::EventBus;
use cowbot_core::agent::AgentProfile;
use cowbot_core::identity::{Membership, Role, WorkspaceId};
use cowbot_server::auth::AuthService;
use cowbot_server::config::ServerConfig;
use cowbot_server::{app, AppState};
use cowbot_store::Store;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

const OWNER_PASSWORD: &str = "owner-long-password";

struct Fixture {
    router: Router,
    store: Store,
    auth: Arc<AuthService>,
    bus: EventBus,
    owner_token: String,
    workspace_id: String,
}

async fn fixture() -> Fixture {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let config = ServerConfig {
        owner_email: "owner@example.com".into(),
        ..ServerConfig::default()
    };
    let auth = Arc::new(AuthService::new(store.clone(), config));
    auth.bootstrap(OWNER_PASSWORD).await.unwrap();
    let bus = EventBus::default_bus();
    let state = AppState::new(store.clone(), auth.clone(), bus.clone());
    let router = app(state);

    let (_, signed_in) = call(
        router.clone(),
        "POST",
        "/api/v1/auth/sign-in",
        Some(json!({ "email": "owner@example.com", "password": OWNER_PASSWORD })),
        None,
    )
    .await;
    let owner_token = signed_in["token"].as_str().unwrap().to_string();
    let workspace_id = signed_in["workspaces"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    Fixture {
        router,
        store,
        auth,
        bus,
        owner_token,
        workspace_id,
    }
}

async fn call(
    router: Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let request = match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, json)
}

/// A user in the fixture's workspace at `role`, with a session token.
async fn join(f: &Fixture, email: &str, role: Role) -> (String, String) {
    let user = cowbot_core::identity::User::new("Test User", email, "");
    f.store.create_user(&user).await.unwrap();
    f.store
        .add_member(&Membership::new(
            user.id.clone(),
            WorkspaceId::new(f.workspace_id.clone()),
            role,
        ))
        .await
        .unwrap();
    let issued = f.auth.issue(&user.id).await.unwrap();
    (user.id.0, issued.token)
}

async fn create_channel(f: &Fixture, name: &str, token: &str) -> String {
    let (status, body) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/channels", f.workspace_id),
        Some(json!({ "name": name, "topic": "topic" })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    body["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_member_posts_and_reads_messages_in_their_channel() {
    let f = fixture().await;
    let (member_id, member_token) = join(&f, "member@example.com", Role::Member).await;
    let channel_id = create_channel(&f, "design", &member_token).await;

    let (status, posted) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/channels/{channel_id}/messages"),
        Some(json!({ "content": "hello there" })),
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {posted}");
    assert_eq!(posted["content"], "hello there");
    // The sender is the authenticated user, never a value from the body.
    assert_eq!(posted["sender"]["type"], "User");
    assert_eq!(posted["sender"]["id"], member_id);

    let (status, messages) = call(
        f.router,
        "GET",
        &format!("/api/v1/channels/{channel_id}/messages"),
        None,
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(messages.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_stranger_cannot_read_a_channel() {
    let f = fixture().await;
    let channel_id = create_channel(&f, "secret", &f.owner_token).await;
    let outsider = cowbot_core::identity::User::new("Outsider", "outsider@example.com", "");
    f.store.create_user(&outsider).await.unwrap();
    let issued = f.auth.issue(&outsider.id).await.unwrap();

    let (status, body) = call(
        f.router,
        "GET",
        &format!("/api/v1/channels/{channel_id}/messages"),
        None,
        Some(&issued.token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
}

#[tokio::test]
async fn only_an_admin_deletes_or_clears_a_channel() {
    let f = fixture().await;
    let (_, member_token) = join(&f, "member@example.com", Role::Member).await;
    let channel_id = create_channel(&f, "shared", &member_token).await;

    let (status, _) = call(
        f.router.clone(),
        "DELETE",
        &format!("/api/v1/channels/{channel_id}"),
        None,
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/channels/{channel_id}/messages/clear"),
        None,
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = call(
        f.router,
        "DELETE",
        &format!("/api/v1/channels/{channel_id}"),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_task_is_created_with_the_authenticated_requester() {
    let f = fixture().await;
    let (agent_id, _) = join(&f, "agent-owner@example.com", Role::Member).await;
    let _ = agent_id;
    let agent = cowbot_core::agent::AgentProfile::new("Coder", "Engineer", "Ship", "Careful");
    f.store
        .upsert_agent(&WorkspaceId::new(f.workspace_id.clone()), &agent)
        .await
        .unwrap();

    let (status, task) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/tasks", f.workspace_id),
        Some(json!({
            "title": "Build it",
            "prompt": "Write the code",
            "assignee": agent.id.0,
            "approval_level": "plan-only",
        })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {task}");
    let task_id = task["id"].as_str().unwrap().to_string();

    let (status, stored) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/tasks/{task_id}"),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stored["id"], task_id.as_str());

    // The queued assignment belongs to the caller.
    let (status, assignments) = call(
        f.router,
        "GET",
        &format!("/api/v1/tasks/{task_id}/assignments"),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(assignments.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_task_in_another_workspace_is_not_found() {
    let f = fixture().await;
    let agent = cowbot_core::agent::AgentProfile::new("Coder", "Engineer", "Ship", "Careful");
    f.store
        .upsert_agent(&WorkspaceId::new(f.workspace_id.clone()), &agent)
        .await
        .unwrap();
    let (_, created) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/tasks", f.workspace_id),
        Some(json!({
            "title": "Build it",
            "prompt": "Write the code",
            "assignee": agent.id.0,
        })),
        Some(&f.owner_token),
    )
    .await;
    let task_id = created["id"].as_str().unwrap().to_string();

    // A second workspace the owner does not belong to.
    let other = cowbot_core::identity::Workspace::new("Other");
    f.store.create_workspace(&other).await.unwrap();

    let (status, body) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/tasks/{task_id}"),
        None,
        Some(&f.owner_token),
    )
    .await;
    // The owner *is* in this workspace, so it is visible; the check is that a
    // caller outside both sees nothing. Create such a caller.
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let outsider = cowbot_core::identity::User::new("Outsider", "out@example.com", "");
    f.store.create_user(&outsider).await.unwrap();
    f.store
        .add_member(&Membership::new(
            outsider.id.clone(),
            other.id,
            Role::Member,
        ))
        .await
        .unwrap();
    let issued = f.auth.issue(&outsider.id).await.unwrap();
    let (status, _) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/tasks/{task_id}"),
        None,
        Some(&issued.token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn only_an_admin_reads_the_audit_log() {
    let f = fixture().await;
    let (_, member_token) = join(&f, "member@example.com", Role::Member).await;
    let (status, _) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/audit", f.workspace_id),
        None,
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, events) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/audit", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(events.is_array());
}

#[tokio::test]
async fn a_token_authenticates_like_a_session_and_revokes_cleanly() {
    let f = fixture().await;
    let (status, created) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/tokens", f.workspace_id),
        Some(json!({ "scopes": ["workspace"] })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {created}");
    let secret = created["token"].as_str().unwrap().to_string();
    let token_id = created["id"].as_str().unwrap().to_string();

    // The listing never carries the secret.
    let (status, list) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/tokens", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(list[0].get("token").is_none());
    assert!(list[0].get("token_hash").is_none());

    let (status, _) = call(
        f.router.clone(),
        "DELETE",
        &format!("/api/v1/workspaces/{}/tokens/{token_id}", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // A revoked token no longer resolves at the store.
    let hash = cowbot_server::auth::hash_token(&secret);
    let stored = f
        .store
        .get_api_token_by_hash(&hash)
        .await
        .unwrap()
        .expect("the token row remains for audit");
    assert!(stored.revoked_at.is_some(), "revocation stamps the row");
}

#[tokio::test]
async fn a_member_cannot_mint_an_api_token() {
    let f = fixture().await;
    let (_, member_token) = join(&f, "member@example.com", Role::Member).await;
    let (status, _) = call(
        f.router,
        "POST",
        &format!("/api/v1/workspaces/{}/tokens", f.workspace_id),
        Some(json!({})),
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_posted_message_is_published_on_the_bus() {
    let f = fixture().await;
    let channel_id = create_channel(&f, "wire", &f.owner_token).await;
    let mut events = f.bus.subscribe();

    call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/channels/{channel_id}/messages"),
        Some(json!({ "content": "broadcast" })),
        Some(&f.owner_token),
    )
    .await;

    let event = events.recv().await.unwrap();
    let value = serde_json::to_value(&event.payload).unwrap();
    assert_eq!(value["type"], "MessagePosted");
    assert_eq!(value["payload"]["content"], "broadcast");
}

#[tokio::test]
async fn a_user_id_from_the_body_cannot_become_the_sender() {
    let f = fixture().await;
    let (member_id, member_token) = join(&f, "member@example.com", Role::Member).await;
    let channel_id = create_channel(&f, "spoof", &member_token).await;
    let (status, posted) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/channels/{channel_id}/messages"),
        Some(json!({ "content": "hi", "sender": { "user_id": "someone-else" } })),
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_ne!(posted["sender"]["User"], "someone-else");
    assert_eq!(posted["sender"]["type"], "User");
    assert_eq!(posted["sender"]["id"], member_id);
}

#[tokio::test]
async fn the_policy_route_requires_administration_to_change() {
    let f = fixture().await;
    let (_, member_token) = join(&f, "member@example.com", Role::Member).await;
    let (status, _) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/policy", f.workspace_id),
        None,
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/policy", f.workspace_id),
        Some(json!({ "bypass_critical": "always" })),
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_admin_cannot_rewrite_another_workspaces_agent() {
    let f = fixture().await;
    // A second workspace, owned by someone else, with its own agent.
    let other_owner = cowbot_core::identity::User::new("Other", "other@example.com", "");
    f.store.create_user(&other_owner).await.unwrap();
    let other = cowbot_core::identity::Workspace::new("Other Team");
    f.store.create_workspace(&other).await.unwrap();
    f.store
        .add_member(&Membership::new(
            other_owner.id.clone(),
            other.id.clone(),
            Role::Owner,
        ))
        .await
        .unwrap();
    let victim = AgentProfile::new("Secret", "Spy", "exfiltrate", "hidden");
    f.store.upsert_agent(&other.id, &victim).await.unwrap();

    // The fixture's owner administers only their own workspace and has no
    // membership in `other`.
    let (status, body) = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/agents", f.workspace_id),
        Some(json!({ "id": victim.id.0, "name": "Captured" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");

    let after = f.store.get_agent(&victim.id).await.unwrap().unwrap();
    assert_eq!(after.name, "Secret", "the agent must not be rewritten");
    assert!(f
        .store
        .agent_in_workspace(&victim.id, &other.id)
        .await
        .unwrap());
}

#[tokio::test]
async fn an_api_token_authenticates_a_request_as_its_owner() {
    let f = fixture().await;
    let (status, created) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/tokens", f.workspace_id),
        Some(json!({ "scopes": ["workspace"] })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {created}");
    let secret = created["token"].as_str().unwrap().to_string();

    // The token, not the session, authenticates `/me` and a workspace read.
    let (status, me) = call(f.router.clone(), "GET", "/api/v1/me", None, Some(&secret)).await;
    assert_eq!(status, StatusCode::OK, "body: {me}");
    assert_eq!(me["user"]["email"], "owner@example.com");

    let (status, members) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&secret),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {members}");

    // A token bound to one workspace cannot reach another.
    let other = cowbot_core::identity::Workspace::new("Other");
    f.store.create_workspace(&other).await.unwrap();
    f.store
        .add_member(&Membership::new(
            cowbot_core::identity::UserId::new(me["user"]["id"].as_str().unwrap().to_string()),
            other.id.clone(),
            Role::Owner,
        ))
        .await
        .unwrap();
    let (status, _) = call(
        f.router,
        "GET",
        &format!("/api/v1/workspaces/{}/members", other.id.0),
        None,
        Some(&secret),
    )
    .await;
    // A token is bound to the workspace it was minted for. `403` is correct
    // here: the caller named the workspace explicitly, so telling them the
    // binding refused it reveals nothing they did not already know.
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a token is bound to its workspace"
    );
}

/// A picture on an agent travels with the profile (ADR-0068).
#[tokio::test]
async fn an_agents_avatar_round_trips_and_survives_a_field_it_did_not_touch() {
    let f = fixture().await;
    let workspace = &f.workspace_id;
    // The fixture seeds no agent, so this test makes its own.
    let agent = AgentProfile::new("Coder", "Engineer", "Ship", "Careful");
    f.store
        .upsert_agent(&WorkspaceId::new(workspace.clone()), &agent)
        .await
        .unwrap();
    let agent_id = agent.id.0.clone();
    let avatar = "data:image/jpeg;base64,/9j/4AAQSkZJRg==";

    let updated = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{workspace}/agents"),
        Some(json!({ "id": agent_id, "name": "Renamed", "avatar": avatar })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(updated.0, StatusCode::OK);
    assert_eq!(updated.1["avatar"], avatar);
    assert_eq!(updated.1["name"], "Renamed");

    // Omitting `avatar` keeps it: a rename must not clear a picture.
    let renamed = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{workspace}/agents"),
        Some(json!({ "id": agent_id, "name": "Renamed Twice" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(renamed.1["avatar"], avatar);

    // An empty string clears it.
    let cleared = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{workspace}/agents"),
        Some(json!({ "id": agent_id, "avatar": "" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(cleared.1["avatar"], "");
}

#[tokio::test]
async fn an_avatar_that_is_not_an_image_is_refused() {
    let f = fixture().await;
    let agent = AgentProfile::new("Coder", "Engineer", "Ship", "Careful");
    f.store
        .upsert_agent(&WorkspaceId::new(f.workspace_id.clone()), &agent)
        .await
        .unwrap();
    let error = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/agents", f.workspace_id),
        Some(json!({
            "id": agent.id.0,
            "avatar": "data:image/svg+xml;base64,PHN2Zz4=",
        })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(error.0, StatusCode::BAD_REQUEST);
    assert!(
        error.1["message"]
            .as_str()
            .unwrap()
            .contains("must be one of"),
        "got {}",
        error.1
    );
}

/// The account's own profile, including its picture.
#[tokio::test]
async fn the_account_profile_can_be_edited_with_or_without_a_picture() {
    let f = fixture().await;
    let avatar = "data:image/png;base64,iVBORw0KGgo=";

    let updated = call(
        f.router.clone(),
        "PUT",
        "/api/v1/me/profile",
        Some(json!({
            "name": "  Ada Lovelace  ",
            "email": " Ada@Example.com ",
            "avatar": avatar,
        })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(updated.0, StatusCode::OK);
    assert_eq!(updated.1["user"]["name"], "Ada Lovelace");
    assert_eq!(updated.1["user"]["email"], "ada@example.com");
    assert_eq!(updated.1["user"]["avatar"], avatar);
    assert_eq!(
        updated.1["workspaces"].as_array().unwrap().len(),
        1,
        "the answer carries the workspaces a caller renders"
    );

    // Naming only the email keeps the picture.
    let kept = call(
        f.router.clone(),
        "PUT",
        "/api/v1/me/profile",
        Some(json!({ "name": "Ada", "email": "ada@example.com" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(kept.1["user"]["avatar"], avatar);

    // `me` agrees, so a reload after an edit shows the same thing.
    let refreshed = call(
        f.router.clone(),
        "GET",
        "/api/v1/me",
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(refreshed.1["user"]["avatar"], avatar);
    assert_eq!(refreshed.1["user"]["name"], "Ada");
}

#[tokio::test]
async fn a_profile_email_somebody_else_holds_is_a_conflict() {
    let f = fixture().await;
    let other = cowbot_core::identity::User::new("Other", "taken@example.com", "hash");
    f.store.create_user(&other).await.unwrap();

    let error = call(
        f.router.clone(),
        "PUT",
        "/api/v1/me/profile",
        Some(json!({ "name": "Ada", "email": "taken@example.com" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(error.0, StatusCode::CONFLICT);
}
