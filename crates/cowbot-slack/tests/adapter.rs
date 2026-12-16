//! The Slack adapter's private-delivery path against a fake Web API
//! (ADR-0091).

use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::routing::post;
use axum::{Form, Json, Router};
use cowbot_core::integration::IntegrationId;
use cowbot_integrations::adapter::Integration as _;
use cowbot_integrations::model::{ChunkPart, ExternalAuthor, OutboundContent, OutboundTarget};
use cowbot_slack::{SlackConfig, SlackIntegration};
use serde_json::{json, Value};

#[derive(Default)]
struct Recorded {
    opened_for: Mutex<Vec<String>>,
    posted: Mutex<Vec<Value>>,
}

#[derive(Clone)]
struct Fake {
    recorded: Arc<Recorded>,
}

async fn conversations_open(
    State(fake): State<Fake>,
    Form(form): Form<Vec<(String, String)>>,
) -> Json<Value> {
    let users = form
        .iter()
        .find(|(key, _)| key == "users")
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    fake.recorded.opened_for.lock().unwrap().push(users);
    Json(json!({ "ok": true, "channel": { "id": "D-dm" } }))
}

async fn chat_post_message(
    State(fake): State<Fake>,
    Form(form): Form<Vec<(String, String)>>,
) -> Json<Value> {
    let map: serde_json::Map<String, Value> = form
        .into_iter()
        .map(|(key, value)| (key, Value::String(value)))
        .collect();
    fake.recorded
        .posted
        .lock()
        .unwrap()
        .push(Value::Object(map));
    Json(json!({ "ok": true, "ts": "1700000000.000100" }))
}

async fn serve(fake: Fake) -> String {
    let router = Router::new()
        .route("/{method}", post(dispatch))
        .with_state(fake);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{address}")
}

async fn dispatch(
    State(fake): State<Fake>,
    Path(method): Path<String>,
    form: Form<Vec<(String, String)>>,
) -> Json<Value> {
    match method.as_str() {
        "conversations.open" => conversations_open(State(fake), form).await,
        "chat.postMessage" => chat_post_message(State(fake), form).await,
        other => Json(json!({ "ok": false, "error": format!("unexpected method {other}") })),
    }
}

fn config(base: &str) -> SlackConfig {
    SlackConfig::from_json(&format!(
        r#"{{"bot_token":"xoxb-test","app_token":"xapp-test","api_base":"{base}"}}"#
    ))
    .unwrap()
}

#[tokio::test]
async fn a_private_note_opens_a_conversation_with_the_sender_and_posts_there() {
    let fake = Fake {
        recorded: Arc::default(),
    };
    let base = serve(fake.clone()).await;
    let adapter = SlackIntegration::new(config(&base));
    let integration = IntegrationId::new("i1");
    let target = OutboundTarget::new(&integration, "C024");
    let author = ExternalAuthor {
        external_id: "U-ghost".into(),
        display_name: "Ghost".into(),
        is_bot: false,
    };
    let content = OutboundContent {
        text: "you are not on the asker list".into(),
        thread_id: None,
        part: ChunkPart { index: 0, total: 1 },
    };

    assert!(adapter
        .deliver_private(&target, &author, &content)
        .await
        .unwrap());
    assert_eq!(
        fake.recorded.opened_for.lock().unwrap().clone(),
        vec!["U-ghost".to_string()]
    );
    let posted = fake.recorded.posted.lock().unwrap().clone();
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0]["channel"], "D-dm");
    assert_eq!(posted[0]["text"], "you are not on the asker list");
}
