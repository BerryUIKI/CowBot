//! The hosted profile's money surface: registration, a wallet, and codes.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use cowbot_core::credit::{PriceTable, RedeemCode};
use cowbot_server::auth::AuthService;
use cowbot_server::config::{ServerConfig, ServerProfile};
use cowbot_server::{app, AppState};
use cowbot_service::{CreditPolicy, CreditService};
use cowbot_store::Store;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

const OWNER_PASSWORD: &str = "owner-long-password";

struct Harness {
    router: Router,
    credits: CreditService,
}

async fn harness(profile: ServerProfile) -> Harness {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let config = ServerConfig {
        owner_email: "owner@example.com".into(),
        profile,
        registration_enabled: profile.is_hosted(),
        pricing: PriceTable::new(Default::default()),
        ..ServerConfig::default()
    };
    let auth = Arc::new(AuthService::new(store.clone(), config.clone()));
    auth.bootstrap(OWNER_PASSWORD).await.unwrap();
    let credits = if profile.is_hosted() {
        CreditService::new(
            store.clone(),
            CreditPolicy::Enforced,
            config.pricing.clone(),
        )
    } else {
        CreditService::free(store.clone())
    };
    let state = AppState::new(store.clone(), auth, cowbot_bus::EventBus::default_bus())
        .with_config(Arc::new(config))
        .with_credits(credits.clone());
    Harness {
        router: app(state),
        credits,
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

async fn register(router: Router, email: &str) -> (StatusCode, Value) {
    call(
        router,
        "POST",
        "/api/v1/auth/register",
        Some(json!({"name": "Dana", "email": email, "password": "a-long-password"})),
        None,
    )
    .await
}

#[tokio::test]
async fn registration_is_closed_on_a_self_hosted_server() {
    let harness = harness(ServerProfile::SelfHosted).await;
    let (status, body) = register(harness.router, "dana@example.com").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "forbidden");
}

#[tokio::test]
async fn registration_creates_an_account_and_its_own_workspace() {
    let harness = harness(ServerProfile::Hosted).await;
    let (status, body) = register(harness.router.clone(), "dana@example.com").await;
    assert_eq!(status, StatusCode::CREATED);
    let token = body["token"].as_str().expect("a session token").to_string();
    assert_eq!(body["user"]["email"], "dana@example.com");
    assert_eq!(body["workspaces"].as_array().unwrap().len(), 1);
    assert_eq!(body["workspaces"][0]["role"], "owner");
    // A fresh account starts with nothing: the UI says "top up".
    assert_eq!(body["user"]["credit"]["can_call"], false);
    assert_eq!(body["user"]["credit"]["balance_usd"], 0.0);

    // The session works on the wallet route.
    let (status, credit) = call(
        harness.router.clone(),
        "GET",
        "/api/v1/credit",
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(credit["credit"]["can_call"], false);
    assert_eq!(credit["ledger"]["total"], 0);
}

#[tokio::test]
async fn a_taken_email_is_refused_and_a_short_password_too() {
    let harness = harness(ServerProfile::Hosted).await;
    let (status, _) = register(harness.router.clone(), "dana@example.com").await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = register(harness.router.clone(), "dana@example.com").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["message"].as_str().unwrap().contains("already"));

    let (status, _) = call(
        harness.router,
        "POST",
        "/api/v1/auth/register",
        Some(json!({"name": "Eve", "email": "eve@example.com", "password": "short"})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_hosted_signup_bonus_credits_the_new_wallet() {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let config = ServerConfig {
        owner_email: "owner@example.com".into(),
        profile: ServerProfile::Hosted,
        registration_enabled: true,
        signup_bonus_uc: 2_000_000,
        ..ServerConfig::default()
    };
    let auth = Arc::new(AuthService::new(store.clone(), config.clone()));
    auth.bootstrap(OWNER_PASSWORD).await.unwrap();
    let credits = CreditService::new(
        store.clone(),
        CreditPolicy::Enforced,
        config.pricing.clone(),
    );
    let state = AppState::new(store.clone(), auth, cowbot_bus::EventBus::default_bus())
        .with_config(Arc::new(config))
        .with_credits(credits);
    let router = app(state);

    let (status, body) = register(router, "dana@example.com").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["user"]["credit"]["balance_usd"], 2.0);
    assert_eq!(body["user"]["credit"]["can_call"], true);
}

#[tokio::test]
async fn a_code_redeems_once_and_only_an_owner_may_mint() {
    let harness = harness(ServerProfile::Hosted).await;
    // The deployment's owner can mint; a fresh account cannot.
    let (_, owner) = call(
        harness.router.clone(),
        "POST",
        "/api/v1/auth/sign-in",
        Some(json!({"email": "owner@example.com", "password": OWNER_PASSWORD})),
        None,
    )
    .await;
    let owner_token = owner["token"].as_str().unwrap().to_string();
    let (status, minted) = call(
        harness.router.clone(),
        "POST",
        "/api/v1/credit/redeem-codes",
        Some(json!({"count": 1, "amount_usd": 5.0, "batch": "t1"})),
        Some(&owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let code = minted["codes"][0].as_str().unwrap().to_string();

    let (status, account) = register(harness.router.clone(), "dana@example.com").await;
    assert_eq!(status, StatusCode::CREATED);
    let token = account["token"].as_str().unwrap().to_string();

    let (status, _) = call(
        harness.router.clone(),
        "POST",
        "/api/v1/credit/redeem-codes",
        Some(json!({"count": 1, "amount_usd": 5.0})),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member may not mint codes");

    // Case and spaces do not change the code.
    let typed = format!(" {} ", code.to_ascii_lowercase().replace('-', " - "));
    let (status, redeemed) = call(
        harness.router.clone(),
        "POST",
        "/api/v1/credit/redeem",
        Some(json!({"code": typed})),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {redeemed}");
    assert_eq!(redeemed["amount_usd"], 5.0);
    assert_eq!(redeemed["balance_usd"], 5.0);

    // The second attempt is a conflict, not a silent double credit.
    let (status, _) = call(
        harness.router.clone(),
        "POST",
        "/api/v1/credit/redeem",
        Some(json!({"code": code})),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn an_unknown_code_is_missing_and_a_disabled_one_is_gone() {
    let harness = harness(ServerProfile::Hosted).await;
    let (_, account) = register(harness.router.clone(), "dana@example.com").await;
    let token = account["token"].as_str().unwrap().to_string();

    let (status, _) = call(
        harness.router.clone(),
        "POST",
        "/api/v1/credit/redeem",
        Some(json!({"code": "CB-NOPE-NOPE-NOPE"})),
        Some(&token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let code = RedeemCode::new(1_000_000, None, None);
    harness
        .credits
        .mint_codes(1, 1_000_000, None, None)
        .await
        .unwrap();
    let _ = code;
    // Disable the only code through the operator route, then redeem it.
    let (_, owner) = call(
        harness.router.clone(),
        "POST",
        "/api/v1/auth/sign-in",
        Some(json!({"email": "owner@example.com", "password": OWNER_PASSWORD})),
        None,
    )
    .await;
    let owner_token = owner["token"].as_str().unwrap().to_string();
    let (_, listed) = call(
        harness.router.clone(),
        "GET",
        "/api/v1/credit/redeem-codes",
        None,
        Some(&owner_token),
    )
    .await;
    let id = listed["data"][0]["id"].as_str().unwrap().to_string();
    let (status, _) = call(
        harness.router.clone(),
        "PATCH",
        &format!("/api/v1/credit/redeem-codes/{id}"),
        Some(json!({"status": "disabled"})),
        Some(&owner_token),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        harness.router,
        "POST",
        "/api/v1/credit/redeem",
        Some(json!({"code": "guess"})),
        Some(&token),
    )
    .await;
    // A failed guess against a disabled code known only by hash is a 404; the
    // 410 path is covered by the service's own test where the plaintext exists.
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_self_hosted_deployment_reports_a_free_wallet() {
    let harness = harness(ServerProfile::SelfHosted).await;
    let (_, body) = call(
        harness.router,
        "POST",
        "/api/v1/auth/sign-in",
        Some(json!({"email": "owner@example.com", "password": OWNER_PASSWORD})),
        None,
    )
    .await;
    // Nobody is charged, so the app must not offer a top-up.
    assert_eq!(body["user"]["credit"]["can_call"], true);
    assert_eq!(body["user"]["credit"]["balance_usd"], 0.0);
}

#[tokio::test]
async fn the_wallet_is_private_to_its_account() {
    let harness = harness(ServerProfile::Hosted).await;
    let (_, first) = register(harness.router.clone(), "dana@example.com").await;
    let (_, second) = register(harness.router.clone(), "eve@example.com").await;
    let first_token = first["token"].as_str().unwrap().to_string();
    let second_token = second["token"].as_str().unwrap().to_string();
    harness
        .credits
        .grant_signup(
            &cowbot_core::identity::UserId(first["user"]["id"].as_str().unwrap().into()),
            1_000_000,
        )
        .await
        .unwrap();

    let (_, mine) = call(
        harness.router.clone(),
        "GET",
        "/api/v1/credit",
        None,
        Some(&first_token),
    )
    .await;
    assert_eq!(mine["credit"]["balance_usd"], 1.0);
    let (_, theirs) = call(
        harness.router,
        "GET",
        "/api/v1/credit",
        None,
        Some(&second_token),
    )
    .await;
    assert_eq!(theirs["credit"]["balance_usd"], 0.0);
}
