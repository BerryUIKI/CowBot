//! Router selection and roster helpers for group conversations (ADR-0032).

use super::*;

/// Run one router completion under its timeout.
///
/// The timeout is a separate helper so the failure paths are testable with a
/// short duration; the caller always uses [`ROUTER_TIMEOUT`].
pub(super) async fn complete_with_timeout(
    llm: Arc<dyn LlmProvider>,
    request: &ChatCompletionRequest,
    timeout: Duration,
) -> Result<ChatCompletionResponse, String> {
    match tokio::time::timeout(timeout, llm.chat_complete(request)).await {
        Ok(Ok(response)) => Ok(response),
        Ok(Err(error)) => Err(format!("the router call failed: {error}")),
        Err(_) => Err("the router timed out".to_string()),
    }
}

/// Parse the router's JSON answer into names and an optional reason.
pub(super) fn parse_router_response(
    content: &str,
) -> Result<(Vec<String>, Option<String>), String> {
    let (Some(start), Some(end)) = (content.find('{'), content.rfind('}')) else {
        return Err("the router returned invalid JSON".to_string());
    };
    if end < start {
        return Err("the router returned invalid JSON".to_string());
    }
    let value: serde_json::Value = serde_json::from_str(&content[start..=end])
        .map_err(|_| "the router returned invalid JSON".to_string())?;

    let mut names = Vec::new();
    match value.get("agents") {
        Some(serde_json::Value::Array(items)) => {
            for item in items {
                if let Some(name) = item.as_str() {
                    names.push(name.to_string());
                }
            }
        }
        Some(serde_json::Value::String(name)) => names.push(name.clone()),
        _ => {}
    }
    if let Some(name) = value.get("agent").and_then(serde_json::Value::as_str) {
        names.push(name.to_string());
    }
    if names.is_empty() {
        return Err("the router selected nobody".to_string());
    }

    let reason = value
        .get("reason")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(str::to_string);
    Ok((names, reason))
}

/// Match router names against the roster, preserving the router's order.
pub(super) fn select_participants(
    names: &[String],
    participants: &[AgentProfile],
) -> Vec<AgentProfile> {
    let mut selected: Vec<AgentProfile> = Vec::new();
    for name in names {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let Some(agent) = participants.iter().find(|agent| {
            agent.name.eq_ignore_ascii_case(name) || agent.id.0.eq_ignore_ascii_case(name)
        }) else {
            continue;
        };
        if selected.iter().any(|existing| existing.id == agent.id) {
            continue;
        }
        selected.push(agent.clone());
        if selected.len() >= MAX_ROUTED_AGENTS {
            break;
        }
    }
    selected
}

pub(super) fn truncate_chars(value: &str, max: usize) -> String {
    let mut chars = value.chars();
    let truncated = chars.by_ref().take(max).collect::<String>();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

pub(super) fn truncate_title(title: &str) -> String {
    let chars = title.chars().collect::<Vec<_>>();
    if chars.len() <= MAX_TITLE_CHARS {
        return title.to_string();
    }
    chars[..MAX_TITLE_CHARS]
        .iter()
        .collect::<String>()
        .trim_end()
        .to_string()
}

pub(super) fn cache_summary(totals: &UsageTotals) -> CacheUsageSummary {
    CacheUsageSummary {
        calls: totals.calls,
        cached_input_tokens: totals.cached_input_tokens,
        total_input_tokens: totals.total_input_tokens(),
    }
}

/// Resolve the participant that answers an unaddressed group message.
///
/// A stored responder that is no longer a participant falls back to the
/// built-in primary assistant — the legacy agent named `main` or the default
/// named `CowBot` — then to the first participant in order. The boolean reports
/// that fallback happened so the turn can explain it.
/// An unset responder stays silent.
/// The agent who wrote the last assistant entry any participant can see.
///
/// The rotation starts after this speaker. Direct branches diverge after a
/// while, so the newest assistant entry across the roster is the best single
/// answer to "who spoke last"; when there is none, the rotation starts at the
/// first participant.
pub(super) async fn last_group_speaker(
    store: &Store,
    channel: &Channel,
    participants: &[AgentProfile],
) -> CowResult<Option<AgentId>> {
    let mut latest: Option<(DateTime<Utc>, AgentId)> = None;
    for participant in participants {
        let entries = store
            .list_context_entries(&channel.id, &participant.id)
            .await?;
        for entry in entries {
            if entry.role != ContextRole::Assistant {
                continue;
            }
            let author = entry
                .author_agent_id
                .clone()
                .unwrap_or(entry.agent_id.clone());
            if latest
                .as_ref()
                .is_none_or(|(at, _)| entry.created_at >= *at)
            {
                latest = Some((entry.created_at, author));
            }
        }
    }
    Ok(latest.map(|(_, author)| author))
}

/// Why the rotation picked the participant it did, for the Answered-by line.
pub(crate) fn rotation_reason(muted: usize) -> String {
    if muted > 0 {
        format!(
            "The rotation picked the next participant after the last speaker, \
             skipping {muted} muted participant(s)."
        )
    } else {
        "The rotation picked the next participant after the last speaker.".to_string()
    }
}

pub(crate) fn resolve_default_responder<'a>(
    settings: &ConversationSettings,
    participants: &'a [AgentProfile],
) -> (Option<&'a AgentProfile>, bool) {
    let Some(stored) = &settings.default_responder else {
        return (None, false);
    };
    if let Some(agent) = participants.iter().find(|agent| &agent.id == stored) {
        return (Some(agent), false);
    }
    let fallback = participants
        .iter()
        .find(|agent| {
            agent.name.eq_ignore_ascii_case("main") || agent.name.eq_ignore_ascii_case("cowbot")
        })
        .or_else(|| participants.first());
    (fallback, fallback.is_some())
}
