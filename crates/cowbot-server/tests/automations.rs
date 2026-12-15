//! Automation routes (ADR-0090).
//!
//! These cover what belongs to the API rather than the scheduler: who may
//! write, that another workspace's automation reads as missing, and that an
//! invalid schedule or missing trigger is refused where it is saved.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use cowbot_bus::EventBus;
use cowbot_core::agent::AgentProfile;
use cowbot_core::identity::{Membership, Role, User, WorkspaceId};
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
    owner_token: String,
    workspace_id: String,
    agent_id: String,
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
    let router = app(AppState::new(
        store.clone(),
        auth.clone(),
        EventBus::default_bus(),
    ));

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

    let agent = AgentProfile::new(
        "Runner",
        "You run scheduled tasks.",
        "Keep checks green",
        "Careful",
    );
    store
        .upsert_agent(&WorkspaceId::new(workspace_id.clone()), &agent)
        .await
        .unwrap();

    Fixture {
        router,
        store,
        auth,
        owner_token,
        workspace_id,
        agent_id: agent.id.0,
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

async fn join(f: &Fixture, email: &str, role: Role) -> String {
    let user = User::new("Test User", email, "");
    f.store.create_user(&user).await.unwrap();
    f.store
        .add_member(&Membership::new(
            user.id.clone(),
            WorkspaceId::new(f.workspace_id.clone()),
            role,
        ))
        .await
        .unwrap();
    f.auth.issue(&user.id).await.unwrap().token
}

fn schedule_body(f: &Fixture, name: &str) -> Value {
    json!({
        "name": name,
        "prompt": "Check the repository and report changes.",
        "assignee": f.agent_id,
        "approval_level": "ask",
        "schedule": {
            "expression": "FREQ=DAILY;BYHOUR=9;BYMINUTE=0",
            "timezone": "UTC",
        },
        "enabled": true,
    })
}

async fn create(f: &Fixture, token: &str, name: &str) -> (StatusCode, Value) {
    call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/automations", f.workspace_id),
        Some(schedule_body(f, name)),
        Some(token),
    )
    .await
}

#[tokio::test]
async fn create_read_update_and_delete_round_trip() {
    let f = fixture().await;
    let (status, created) = create(&f, &f.owner_token, "Nightly check").await;
    assert_eq!(status, StatusCode::CREATED, "body: {created}");
    let id = created["id"].as_str().unwrap().to_string();
    assert!(!created["next_run_at"].is_null());
    assert_eq!(created["missed_run_grace_minutes"], 30);

    let (status, listed) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/automations", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed.as_array().unwrap().len(), 1);

    let (status, fetched) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/automations/{id}", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["name"], "Nightly check");

    let (status, updated) = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/automations/{id}", f.workspace_id),
        Some(json!({ "name": "Renamed", "enabled": false })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {updated}");
    assert_eq!(updated["name"], "Renamed");
    assert_eq!(updated["enabled"], false);

    // Clearing the schedule with an explicit null is refused when no other
    // trigger remains: an automation with no trigger could never run.
    let (status, refused) = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/automations/{id}", f.workspace_id),
        Some(json!({ "schedule": null })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {refused}");

    let (status, runs) = call(
        f.router.clone(),
        "GET",
        &format!(
            "/api/v1/workspaces/{}/automations/{id}/runs",
            f.workspace_id
        ),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(runs.as_array().unwrap().is_empty());

    let (status, _) = call(
        f.router.clone(),
        "DELETE",
        &format!("/api/v1/workspaces/{}/automations/{id}", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/automations/{id}", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn invalid_schedules_and_missing_triggers_are_refused() {
    let f = fixture().await;
    let (status, _) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/automations", f.workspace_id),
        Some(json!({
            "name": "No trigger",
            "prompt": "Do something.",
            "assignee": f.agent_id,
            "approval_level": "ask",
        })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/automations", f.workspace_id),
        Some(json!({
            "name": "Bad schedule",
            "prompt": "Do something.",
            "assignee": f.agent_id,
            "approval_level": "ask",
            "schedule": { "expression": "FREQ=MINUTELY", "timezone": "UTC" },
        })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Every role can write, so the refusal a non-member gets is that the
    // workspace does not exist rather than that their role is too weak.
    let outsider_user = User::new("Outsider", "outsider@example.com", "");
    f.store.create_user(&outsider_user).await.unwrap();
    let outsider = f.auth.issue(&outsider_user.id).await.unwrap().token;
    let (status, _) = create(&f, &outsider, "Not allowed").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_member_can_read_create_and_run_but_not_beyond_its_workspace() {
    let f = fixture().await;
    let member = join(&f, "member@example.com", Role::Member).await;
    let (status, created) = create(&f, &member, "Member's check").await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["id"].as_str().unwrap().to_string();

    let (status, listed) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/automations", f.workspace_id),
        None,
        Some(&member),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed.as_array().unwrap().len(), 1);

    // The automation stays private to the workspace it was created in.
    let (status, _) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/other-workspace/automations/{id}"),
        None,
        Some(&member),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn another_workspaces_automation_reads_as_missing() {
    let f = fixture().await;
    let (_, created) = create(&f, &f.owner_token, "Nightly check").await;
    let id = created["id"].as_str().unwrap().to_string();

    let (status, _) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/other-workspace/automations/{id}"),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/other-workspace/automations/{id}"),
        Some(json!({ "enabled": false })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/other-workspace/automations/{id}/runs"),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn run_now_requires_a_configured_provider() {
    let f = fixture().await;
    let (_, created) = create(&f, &f.owner_token, "Nightly check").await;
    let id = created["id"].as_str().unwrap().to_string();

    // The test state has no `TurnExecutor`, the same shape as a deployment
    // without `COWBOT_SERVER_LLM_*`: refusing is honest where a row saying
    // "running" would not be.
    let (status, body) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/automations/{id}/run", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
}
