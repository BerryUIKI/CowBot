//! Workspace membership, role enforcement, and invitations.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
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
    owner_id: String,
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
    let state = AppState::new(
        store.clone(),
        auth.clone(),
        cowbot_bus::EventBus::default_bus(),
    );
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
    let owner_id = signed_in["user"]["id"].as_str().unwrap().to_string();
    let workspace_id = signed_in["workspaces"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    Fixture {
        router,
        store,
        auth,
        owner_token,
        owner_id,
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

/// One request carrying an `X-Forwarded-For`, so a rate limiter counts it
/// against a source the test chooses.
async fn call_from(
    router: Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
    source: &str,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("x-forwarded-for", source);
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

/// Create a second account and issue it a session, returning (id, token).
///
/// The account is not yet a member of any workspace.
async fn add_user(fixture: &Fixture, email: &str) -> (String, String) {
    let user = cowbot_core::identity::User::new("Test User", email, "");
    fixture.store.create_user(&user).await.unwrap();
    let issued = fixture.auth.issue(&user.id).await.unwrap();
    (user.id.0, issued.token)
}

/// Put an existing account into the fixture's workspace at `role`.
async fn join(fixture: &Fixture, user_id: &str, role: cowbot_core::identity::Role) {
    fixture
        .store
        .add_member(&cowbot_core::identity::Membership::new(
            cowbot_core::identity::UserId::new(user_id),
            cowbot_core::identity::WorkspaceId::new(fixture.workspace_id.clone()),
            role,
        ))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_member_lists_the_workspace_members_but_a_stranger_cannot() {
    let f = fixture().await;
    let (status, body) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body[0]["user"]["id"], f.owner_id);
    assert_eq!(body[0]["role"], "owner");

    let (_, outsider) = add_user(&f, "stranger@example.com").await;
    let (status, body) = call(
        f.router,
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&outsider),
    )
    .await;
    // A non-member gets 404, not 403, so membership cannot be probed.
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");
}

#[tokio::test]
async fn each_listed_member_says_whether_the_caller_may_manage_them() {
    let f = fixture().await;
    let (member_id, member_token) = add_user(&f, "member@example.com").await;
    join(&f, &member_id, cowbot_core::identity::Role::Member).await;
    let (admin_id, admin_token) = add_user(&f, "admin@example.com").await;
    join(&f, &admin_id, cowbot_core::identity::Role::Admin).await;

    // An owner may manage everyone, itself included; the last-owner rule lives
    // above this flag, so a `true` does not promise the route will agree.
    let (_, listing) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert!(
        listing
            .as_array()
            .unwrap()
            .iter()
            .all(|member| member["manageable"] == true),
        "an owner manages every row: {listing}"
    );

    // An admin may manage the member and not the owner or a peer.
    let (_, listing) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&admin_token),
    )
    .await;
    let rows = listing.as_array().unwrap();
    let manageable = |id: &str| {
        rows.iter()
            .find(|row| row["user"]["id"] == id)
            .map(|row| row["manageable"].clone())
            .unwrap()
    };
    assert_eq!(manageable(&f.owner_id), json!(false));
    assert_eq!(manageable(&admin_id), json!(false));
    assert_eq!(manageable(&member_id), json!(true));

    // A plain member manages nobody, not even itself.
    let (_, listing) = call(
        f.router,
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&member_token),
    )
    .await;
    assert!(
        listing
            .as_array()
            .unwrap()
            .iter()
            .all(|member| member["manageable"] == false),
        "a member manages no row: {listing}"
    );
}

#[tokio::test]
async fn creating_a_workspace_makes_the_creator_its_owner() {
    let f = fixture().await;
    let (status, created) = call(
        f.router.clone(),
        "POST",
        "/api/v1/workspaces",
        Some(json!({ "name": "Second Team" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {created}");
    assert_eq!(created["role"], "owner");

    let (status, mine) = call(
        f.router,
        "GET",
        "/api/v1/workspaces",
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mine.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn an_admin_manages_members_but_cannot_escalate() {
    let f = fixture().await;
    let (admin_id, admin_token) = add_user(&f, "admin@example.com").await;
    let (member_id, member_token) = add_user(&f, "member@example.com").await;
    join(&f, &admin_id, cowbot_core::identity::Role::Admin).await;
    join(&f, &member_id, cowbot_core::identity::Role::Member).await;
    for (id, role) in [(&admin_id, "admin"), (&member_id, "member")] {
        let (status, _) = call(
            f.router.clone(),
            "PATCH",
            &format!("/api/v1/workspaces/{}/members/{id}", f.workspace_id),
            Some(json!({ "role": role })),
            Some(&f.owner_token),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "seeding {role} failed");
    }

    // An admin may promote a member to admin? No — peer promotion is refused.
    let (status, body) = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/members/{member_id}", f.workspace_id),
        Some(json!({ "role": "admin" })),
        Some(&admin_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "body: {body}");

    // An admin may still manage a member (demote back).
    let (status, _) = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/members/{member_id}", f.workspace_id),
        Some(json!({ "role": "member" })),
        Some(&admin_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // An admin cannot touch the owner.
    let (status, _) = call(
        f.router.clone(),
        "PATCH",
        &format!(
            "/api/v1/workspaces/{}/members/{}",
            f.workspace_id, f.owner_id
        ),
        Some(json!({ "role": "member" })),
        Some(&admin_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A member manages nobody.
    let (status, _) = call(
        f.router,
        "PATCH",
        &format!("/api/v1/workspaces/{}/members/{member_id}", f.workspace_id),
        Some(json!({ "role": "admin" })),
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_last_owner_cannot_be_demoted_or_removed() {
    let f = fixture().await;
    let (status, body) = call(
        f.router.clone(),
        "PATCH",
        &format!(
            "/api/v1/workspaces/{}/members/{}",
            f.workspace_id, f.owner_id
        ),
        Some(json!({ "role": "member" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    assert!(body["message"]
        .as_str()
        .unwrap()
        .contains("at least one owner"));

    let (status, _) = call(
        f.router,
        "DELETE",
        &format!(
            "/api/v1/workspaces/{}/members/{}",
            f.workspace_id, f.owner_id
        ),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn with_a_second_owner_the_first_can_step_down() {
    let f = fixture().await;
    let (second_id, _) = add_user(&f, "second@example.com").await;
    join(&f, &second_id, cowbot_core::identity::Role::Member).await;
    let (status, _) = call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/members/{second_id}", f.workspace_id),
        Some(json!({ "role": "owner" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = call(
        f.router.clone(),
        "PATCH",
        &format!(
            "/api/v1/workspaces/{}/members/{}",
            f.workspace_id, f.owner_id
        ),
        Some(json!({ "role": "member" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn an_invite_joins_the_workspace_once_and_then_is_dead() {
    let f = fixture().await;
    let (status, invite) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        Some(json!({ "role": "member" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {invite}");
    let token = invite["token"].as_str().unwrap().to_string();
    assert_eq!(invite["role"], "member");

    let (_, newcomer) = add_user(&f, "newcomer@example.com").await;
    let (status, joined) = call(
        f.router.clone(),
        "POST",
        "/api/v1/invites/accept",
        Some(json!({ "token": token })),
        Some(&newcomer),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {joined}");
    assert_eq!(joined["role"], "member");
    assert_eq!(joined["id"], f.workspace_id);

    // Accepting again fails: the invite is single-use.
    let (status, _) = call(
        f.router.clone(),
        "POST",
        "/api/v1/invites/accept",
        Some(json!({ "token": token })),
        Some(&newcomer),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The newcomer is now a member of the workspace.
    let (status, members) = call(
        f.router,
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&newcomer),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(members.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn an_invite_cannot_grant_a_role_stronger_than_the_actor_holds() {
    let f = fixture().await;
    let (admin_id, admin_token) = add_user(&f, "admin@example.com").await;
    join(&f, &admin_id, cowbot_core::identity::Role::Admin).await;

    let (status, _) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        Some(json!({ "role": "owner" })),
        Some(&admin_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // An admin can invite a member, and can review the list.
    let (status, _) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        Some(json!({ "role": "member" })),
        Some(&admin_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, list) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        None,
        Some(&admin_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    // The token hash never appears in the listing.
    assert!(list[0].get("token").is_none());
    assert!(list[0].get("token_hash").is_none());
}

#[tokio::test]
async fn a_member_cannot_invite_or_rename() {
    let f = fixture().await;
    let (member_id, member_token) = add_user(&f, "member@example.com").await;
    join(&f, &member_id, cowbot_core::identity::Role::Member).await;

    let (status, _) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        Some(json!({ "role": "member" })),
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = call(
        f.router,
        "PATCH",
        &format!("/api/v1/workspaces/{}", f.workspace_id),
        Some(json!({ "name": "Renamed" })),
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_expired_invite_is_refused_and_dropped() {
    let f = fixture().await;
    let (status, invite) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        Some(json!({ "role": "member" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let invite_id = invite["id"].as_str().unwrap().to_string();
    let token = invite["token"].as_str().unwrap().to_string();

    // Rewind the expiry, so the accept path sees it expire without waiting.
    f.store
        .set_invite_expiry(
            &invite_id,
            chrono::DateTime::parse_from_rfc3339("2000-01-01T00:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc),
        )
        .await
        .unwrap();

    let (_, newcomer) = add_user(&f, "late@example.com").await;
    let (status, body) = call(
        f.router.clone(),
        "POST",
        "/api/v1/invites/accept",
        Some(json!({ "token": token })),
        Some(&newcomer),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert!(body["message"].as_str().unwrap().contains("expired"));

    // It is gone from the listing.
    let (_, list) = call(
        f.router,
        "GET",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(list.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn membership_changes_are_audited() {
    let f = fixture().await;
    let (member_id, _) = add_user(&f, "member@example.com").await;
    join(&f, &member_id, cowbot_core::identity::Role::Member).await;
    call(
        f.router.clone(),
        "PATCH",
        &format!("/api/v1/workspaces/{}/members/{member_id}", f.workspace_id),
        Some(json!({ "role": "admin" })),
        Some(&f.owner_token),
    )
    .await;
    let events = f
        .store
        .list_audit_events(
            &cowbot_core::identity::WorkspaceId::new(f.workspace_id.clone()),
            50,
        )
        .await
        .unwrap();
    assert!(
        events
            .iter()
            .any(|event| event.action == "member.role_changed"),
        "expected a role-change audit event, got {:?}",
        events.iter().map(|e| e.action.clone()).collect::<Vec<_>>()
    );
    let event = events
        .iter()
        .find(|event| event.action == "member.role_changed")
        .unwrap();
    assert_eq!(event.actor, f.owner_id);
    assert_eq!(event.source.as_deref(), Some("human"));
}

#[tokio::test]
async fn removing_a_member_keeps_their_account() {
    let f = fixture().await;
    let (member_id, member_token) = add_user(&f, "member@example.com").await;
    join(&f, &member_id, cowbot_core::identity::Role::Member).await;
    let (status, _) = call(
        f.router.clone(),
        "DELETE",
        &format!("/api/v1/workspaces/{}/members/{member_id}", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // The account still signs in; it just no longer sees the workspace.
    let (status, _) = call(
        f.router,
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&member_token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unprivileged_caller_cannot_probe_valid_enum_values() {
    let f = fixture().await;
    // A member who cannot invite, sending a role the enum does not accept. If
    // the body were parsed before the role check this would be a 400 naming the
    // valid values; instead the role check answers first.
    let member = cowbot_core::identity::User::new("Member", "member@example.com", "");
    f.store.create_user(&member).await.unwrap();
    f.store
        .add_member(&cowbot_core::identity::Membership::new(
            member.id.clone(),
            cowbot_core::identity::WorkspaceId::new(f.workspace_id.clone()),
            cowbot_core::identity::Role::Member,
        ))
        .await
        .unwrap();
    let issued = f.auth.issue(&member.id).await.unwrap();

    let (status, body) = call(
        f.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        Some(json!({ "role": "superuser" })),
        Some(&issued.token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "body: {body}");

    // The privileged path still reports a bad value as a 400.
    let (status, _) = call(
        f.router,
        "POST",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        Some(json!({ "role": "superuser" })),
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// A token nobody has ever had, so a test can tell "already used" from "made
/// up" without creating one.
const UNKNOWN_INVITE: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Create one invitation and return its token.
async fn invite(fixture: &Fixture, role: &str) -> String {
    let (status, body) = call(
        fixture.router.clone(),
        "POST",
        &format!("/api/v1/workspaces/{}/invites", fixture.workspace_id),
        Some(json!({ "role": role })),
        Some(&fixture.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    body["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn redeeming_an_invite_creates_the_account_and_signs_it_in() {
    let f = fixture().await;
    let token = invite(&f, "member").await;

    // No bearer token: the invitation is the credential, and this person has no
    // account to sign in with yet.
    let (status, body) = call(
        f.router.clone(),
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "Newcomer",
            "email": "Newcomer@Example.com",
            "password": "newcomer-long-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["user"]["name"], "Newcomer");
    // The address is normalized, so signing in with either spelling works.
    assert_eq!(body["user"]["email"], "newcomer@example.com");
    assert_eq!(body["workspaces"][0]["id"], f.workspace_id);
    assert_eq!(body["workspaces"][0]["role"], "member");
    let session = body["token"].as_str().unwrap().to_string();

    // The session it handed back works immediately.
    let (status, members) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/members", f.workspace_id),
        None,
        Some(&session),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {members}");
    assert_eq!(members.as_array().unwrap().len(), 2);

    // And the password it chose signs in on its own.
    let (status, signed_in) = call(
        f.router.clone(),
        "POST",
        "/api/v1/auth/sign-in",
        Some(json!({
            "email": "newcomer@example.com",
            "password": "newcomer-long-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {signed_in}");

    // A member may not invite, which is what the invitation's role bought them.
    let (status, _) = call(
        f.router,
        "POST",
        &format!("/api/v1/workspaces/{}/invites", f.workspace_id),
        Some(json!({ "role": "member" })),
        Some(&session),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_redeemed_invite_cannot_be_redeemed_again() {
    let f = fixture().await;
    let token = invite(&f, "member").await;
    let (status, _) = call(
        f.router.clone(),
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "First",
            "email": "first@example.com",
            "password": "first-long-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // Same token, a different person: the invitation is gone, so this reads the
    // same as a token that never existed.
    let (status, _) = call(
        f.router,
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "Second",
            "email": "second@example.com",
            "password": "second-long-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unknown_invite_reads_as_missing_rather_than_invalid() {
    let f = fixture().await;
    let (status, body) = call(
        f.router,
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": UNKNOWN_INVITE,
            "name": "Nobody",
            "email": "nobody@example.com",
            "password": "nobody-long-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
}

#[tokio::test]
async fn redeeming_cannot_take_an_email_that_already_has_an_account() {
    let f = fixture().await;
    let token = invite(&f, "member").await;
    let (status, body) = call(
        f.router.clone(),
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "Impostor",
            "email": "owner@example.com",
            "password": "impostor-long-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");

    // The invitation survives a conflicting attempt, so the right person can
    // still use it.
    let (status, _) = call(
        f.router,
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "Right Person",
            "email": "right@example.com",
            "password": "right-person-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn an_expired_invite_cannot_create_an_account() {
    let f = fixture().await;
    let token = invite(&f, "member").await;
    let invites = f
        .store
        .list_invites(&cowbot_core::identity::WorkspaceId::new(
            f.workspace_id.clone(),
        ))
        .await
        .unwrap();
    f.store
        .set_invite_expiry(
            &invites[0].id,
            chrono::Utc::now() - chrono::Duration::hours(1),
        )
        .await
        .unwrap();

    let (status, body) = call(
        f.router,
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "Late",
            "email": "late@example.com",
            "password": "late-long-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
}

#[tokio::test]
async fn a_short_password_is_refused_before_any_account_exists() {
    let f = fixture().await;
    let token = invite(&f, "member").await;
    let (status, body) = call(
        f.router.clone(),
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "Short",
            "email": "short@example.com",
            "password": "short",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert!(f
        .store
        .get_user_by_email("short@example.com")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_redeemed_account_is_listed_at_the_role_it_was_invited_at() {
    let f = fixture().await;
    let token = invite(&f, "admin").await;
    let (status, body) = call(
        f.router,
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "Second Admin",
            "email": "second-admin@example.com",
            "password": "second-admin-password",
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["workspaces"][0]["role"], "admin");
    // An admin may hand out a member and nothing stronger; the response states
    // it so the desktop's picker never has to derive the policy itself.
    assert_eq!(body["workspaces"][0]["grantable_roles"], json!(["member"]));
}

#[tokio::test]
async fn repeated_failed_redemptions_from_one_source_are_rate_limited() {
    let f = fixture().await;
    let source = "203.0.113.9";
    let attempt = json!({
        "token": UNKNOWN_INVITE,
        "name": "Guesser",
        "email": "guesser@example.com",
        "password": "guesser-long-password",
    });
    for _ in 0..10 {
        let (status, _) = call_from(
            f.router.clone(),
            "POST",
            "/api/v1/invites/redeem",
            Some(attempt.clone()),
            None,
            source,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    // The eleventh is refused before the token is even looked up.
    let (status, body) = call_from(
        f.router.clone(),
        "POST",
        "/api/v1/invites/redeem",
        Some(attempt),
        None,
        source,
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "body: {body}");

    // A different source is untouched: the bucket is per caller.
    let token = invite(&f, "member").await;
    let (status, _) = call_from(
        f.router,
        "POST",
        "/api/v1/invites/redeem",
        Some(json!({
            "token": token,
            "name": "Elsewhere",
            "email": "elsewhere@example.com",
            "password": "elsewhere-long-password",
        })),
        None,
        "198.51.100.4",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

/// A member can read usage; the audit log is admin-only for comparison.
///
/// Token counts are not content, so this route is open to any member. The test
/// also proves the query contract: `range` and `group_by` are validated, and a
/// bad value is a `400` rather than a silently empty report.
#[tokio::test]
async fn usage_is_readable_by_every_member_and_validates_its_query() {
    let f = fixture().await;

    let (status, report) = call(
        f.router.clone(),
        "GET",
        &format!(
            "/api/v1/workspaces/{}/usage?range=all&group_by=model",
            f.workspace_id
        ),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {report}");
    assert_eq!(report["totals"]["calls"], 0);
    assert_eq!(report["group_by"], "model");
    assert_eq!(report["range"]["kind"], "all");
    assert!(report["groups"]
        .as_array()
        .expect("groups array")
        .is_empty());

    let (status, _) = call(
        f.router.clone(),
        "GET",
        &format!("/api/v1/workspaces/{}/usage?range=nonsense", f.workspace_id),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = call(
        f.router,
        "GET",
        &format!(
            "/api/v1/workspaces/{}/usage?group_by=galaxy",
            f.workspace_id
        ),
        None,
        Some(&f.owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
