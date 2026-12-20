//! System notifications for work that finishes while the window is out of sight.
//!
//! The shell is resident (ADR-0064), so a crew run or a waiting approval can
//! complete with nothing on screen. Three events are worth a notification: an
//! approval that is blocking a run, a task run that settled, and an agent reply
//! in a channel (ADR-0093). A muted session never notifies; the user's own
//! messages never do either.
//!
//! Notifications are dropped unless the window is actually out of sight, and
//! unless the device has them switched on. Both answers are read at the moment
//! of the event, so the setting takes effect without a restart.
//!
//! The copy is English: the interface locale lives with the frontend, and a
//! notification can fire while no window exists to report it (ADR-0065).

use std::collections::HashSet;

use cowbot_client::Client;
use cowbot_core::event::EventPayload;
use cowbot_core::task::TaskId;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::{commands, config, sessions, shell};

/// Whether the window is in front of the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// Hidden to the tray, or minimised.
    Hidden,
    /// Open and not minimised.
    Shown,
}

/// Whether an event of this kind should raise a notification.
///
/// Pure so the rule can be tested without a window: a notification the user is
/// already looking at is noise, and a switch that is off means silence.
pub fn wants_notification(enabled: bool, visibility: Visibility) -> bool {
    enabled && visibility == Visibility::Hidden
}

/// The device-local notification sound choice (ADR-0093).
///
/// The system default is the platform's own notification sound; `Silent`
/// sends no sound name at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationSound {
    Default,
    Silent,
    Named(&'static str),
}

/// Map the `notifications_sound` config value to a sound choice.
pub fn sound_for(value: &str) -> NotificationSound {
    match value.trim() {
        "" | "default" => NotificationSound::Default,
        "silent" | "none" => NotificationSound::Silent,
        "ping" => NotificationSound::Named("Ping"),
        "pop" => NotificationSound::Named("Pop"),
        "chime" => NotificationSound::Named("Chime"),
        _ => NotificationSound::Default,
    }
}

/// The sound name passed to the notification plugin, or none for silent.
///
/// The plugin forwards the name to each platform's native notification API;
/// the macOS default token is the platform's own default sound, while Windows
/// and Linux accept a named system sound.
pub fn sound_name(sound: NotificationSound) -> Option<&'static str> {
    match sound {
        NotificationSound::Silent => None,
        NotificationSound::Default => Some(default_sound_name()),
        NotificationSound::Named(name) => Some(name),
    }
}

#[cfg(target_os = "macos")]
fn default_sound_name() -> &'static str {
    "NSUserNotificationDefaultSoundName"
}

#[cfg(not(target_os = "macos"))]
fn default_sound_name() -> &'static str {
    "Default"
}

/// Events that raise a notification while a window is out of sight (ADR-0065,
/// ADR-0093).
///
/// Beyond a settled task and a waiting approval, a channel reply posted by an
/// agent while hidden is news too: the user did not start it in view. The
/// subscriber dedupes per task for task settles; a reply is one message.
fn is_agent_reply(message: &cowbot_core::channel::ChannelMessage) -> bool {
    matches!(message.sender, cowbot_core::channel::Sender::Agent(_))
}

/// Track one window's client for the events worth interrupting for.
///
/// A profile window is a separate runtime, so it needs its own subscription: a
/// notification about one profile must be dropped when that profile's window is
/// in front of the user, however another window is doing. A tap reveals the
/// window it came from.
pub fn install_for_window(app: &AppHandle, label: &str, client: std::sync::Arc<dyn Client>) {
    install_action_handler(app);

    let mut events = client.subscribe();
    let handle = app.clone();
    let tasks = client.clone();
    let window = label.to_string();
    tauri::async_runtime::spawn(async move {
        // `TaskCompleted` and `TaskFailed` are published per assignment, so a
        // crew task settles more than once. Only the first settle is news.
        let mut announced: HashSet<TaskId> = HashSet::new();
        while let Some(event) = events.recv().await {
            // Live status and unread state update the window even while it is
            // visible: the sidebar glyph and bell are not a notification toast
            // (ADR-0093).
            forward_status_event(&handle, &window, &event.payload);
            if let EventPayload::MessagePosted(message) = &event.payload {
                if is_agent_reply(message) {
                    let muted = is_muted(&handle, &window, &message.channel_id);
                    emit_session_status(
                        &handle,
                        &window,
                        serde_json::json!({
                            "channel_id": message.channel_id.0,
                            "status": "done",
                            "unread": !muted,
                            "muted": muted,
                        }),
                    );
                }
            }
            if !wants_notification(enabled(&handle), visibility(&handle, &window)) {
                continue;
            }
            let sound = sound_for(&notification_sound(&handle));
            match event.payload {
                EventPayload::ApprovalRequested {
                    approval,
                    call,
                    reason,
                    ..
                } => {
                    if task_is_muted(&handle, &window, &tasks, &approval.task_id).await {
                        continue;
                    }
                    let detail = match call {
                        Some(call) => format!("{} · {reason}", call.name),
                        None => reason,
                    };
                    show(
                        &handle,
                        &window,
                        "CowBot needs your approval",
                        &detail,
                        sound,
                    );
                }
                EventPayload::TaskCompleted { task_id, .. } => {
                    if !announced.insert(task_id.clone()) {
                        continue;
                    }
                    if task_is_muted(&handle, &window, &tasks, &task_id).await {
                        continue;
                    }
                    let title = task_title(&tasks, &task_id).await;
                    show(&handle, &window, "Task finished", &title, sound);
                }
                EventPayload::TaskFailed { task_id, error } => {
                    if !announced.insert(task_id.clone()) {
                        continue;
                    }
                    if task_is_muted(&handle, &window, &tasks, &task_id).await {
                        continue;
                    }
                    let title = task_title(&tasks, &task_id).await;
                    show(
                        &handle,
                        &window,
                        "Task failed",
                        &format!("{title}: {error}"),
                        sound,
                    );
                }
                EventPayload::MessagePosted(message) => {
                    if !is_agent_reply(&message) || is_muted(&handle, &window, &message.channel_id)
                    {
                        continue;
                    }
                    let Some(channel) = tasks.get_channel(&message.channel_id).await.ok().flatten()
                    else {
                        continue;
                    };
                    let body = preview_text(&message.content);
                    show(
                        &handle,
                        &window,
                        &format!("Reply in {}", channel.name),
                        &body,
                        sound,
                    );
                }
                _ => {}
            }
        }
    });
}

/// The notification the user did something with, by the window label it carries.
///
/// A tap is only useful if it opens the profile the notification was about, so
/// every notification names its window and the handler reads it back.
const WINDOW_EXTRA: &str = "window";

/// Bring the window a tapped notification came from back to the front.
///
/// The platform reports a click for any notification of this app, including one
/// from a window that has since been closed; that case reveals nothing rather
/// than guessing at another profile.
fn install_action_handler(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.notification().on_action(move |action| {
        if action.action_id() != "tap" {
            return;
        }
        let label = action
            .notification()
            .and_then(|notification| notification.extra().get(WINDOW_EXTRA).cloned())
            .and_then(|value| value.as_str().map(str::to_string));
        match label {
            Some(label) => shell::reveal_window(&handle, &label),
            None => shell::reveal(&handle),
        }
    });
}

/// Show one notification, reporting a failure rather than propagating it.
///
/// A platform that refuses the toast must not stop the stream: the run it
/// describes has already finished, and the next event is unrelated.
fn show(app: &AppHandle, label: &str, title: &str, body: &str, sound: NotificationSound) {
    let mut builder = app
        .notification()
        .builder()
        .title(title)
        .body(body)
        .extra(WINDOW_EXTRA, label);
    if let Some(name) = sound_name(sound) {
        builder = builder.sound(name);
    }
    if let Err(error) = builder.show() {
        eprintln!("warning: a notification could not be shown: {error}");
    }
}

/// A reply's text as one short notification line: whitespace collapsed and
/// cut on a character boundary so a long Markdown reply does not fill a toast.
const NOTIFICATION_BODY_LIMIT: usize = 180;

pub fn preview_text(content: &str) -> String {
    let collapsed = content.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= NOTIFICATION_BODY_LIMIT {
        return collapsed;
    }
    let cut: String = collapsed.chars().take(NOTIFICATION_BODY_LIMIT).collect();
    format!("{}…", cut.trim_end())
}

/// Whether the session a task belongs to is muted on this device (ADR-0093).
///
/// A task with no channel (a standalone run) has no session to mute, so it
/// still notifies.
async fn task_is_muted(
    app: &AppHandle,
    label: &str,
    client: &std::sync::Arc<dyn Client>,
    task_id: &TaskId,
) -> bool {
    match client.get_task(task_id).await {
        Ok(Some(task)) => task
            .channel_id
            .as_ref()
            .is_some_and(|channel| is_muted(app, label, channel)),
        _ => false,
    }
}

/// The task's own title, falling back to its id.
///
/// A lookup that fails must not swallow the notification — the id still tells
/// the user which task it was about when they open the window.
async fn task_title(client: &std::sync::Arc<dyn Client>, task_id: &TaskId) -> String {
    match client.get_task(task_id).await {
        Ok(Some(task)) if !task.title.trim().is_empty() => task.title,
        _ => task_id.0.clone(),
    }
}

/// Tell the frontend the derived status one event puts a session in, so a
/// sidebar glyph changes without waiting for a reload (ADR-0093).
///
/// Streamed deltas and tool progress all say "working", which `TurnStarted`
/// already said; emitting one event per token would flood the webview. A
/// posted message is combined with its unread flags in the subscriber below.
fn forward_status_event(app: &AppHandle, label: &str, payload: &EventPayload) {
    use cowbot_core::turn::TurnEvent;
    match payload {
        EventPayload::Turn(
            TurnEvent::TextDelta { .. }
            | TurnEvent::ReasoningDelta { .. }
            | TurnEvent::ToolCallStarted { .. }
            | TurnEvent::ToolCallFinished { .. },
        )
        | EventPayload::MessagePosted(_) => return,
        _ => {}
    }
    let Some(channel_id) = cowbot_core::session_status::event_channel(payload) else {
        return;
    };
    let Some(status) = cowbot_core::session_status::status_after_event(payload) else {
        return;
    };
    emit_session_status(
        app,
        label,
        serde_json::json!({
            "channel_id": channel_id.0,
            "status": status.as_str(),
        }),
    );
}

/// Emit one partial `cowbot-session-status` update to the window (ADR-0093).
fn emit_session_status(app: &AppHandle, label: &str, payload: serde_json::Value) {
    let Some(window) = app.get_webview_window(label) else {
        return;
    };
    use tauri::Emitter;
    let _ = window.emit("cowbot-session-status", payload);
}

/// Where this window's per-session state lives: the device config path and
/// the workspace scope (`"<backend>/<database>"`).
///
/// `None` when the window has no runtime any more — a notification about a
/// window that has closed is not filtered by a session it can no longer read.
fn session_scope_for(app: &AppHandle, label: &str) -> Option<(std::path::PathBuf, String)> {
    let config_path = config_path(app)?;
    let session = app
        .try_state::<sessions::Sessions>()
        .and_then(|sessions| sessions.get(label))?;
    let scope = format!("{}/{}", session.backend_scope(), session.active_database);
    Some((config_path, scope))
}

/// Whether this session is muted on this device (ADR-0093).
fn is_muted(app: &AppHandle, label: &str, channel_id: &cowbot_core::channel::ChannelId) -> bool {
    session_scope_for(app, label)
        .is_some_and(|(path, scope)| commands::channel_is_muted(&path, &scope, channel_id))
}

/// The configured notification sound, read fresh so a change applies at once.
fn notification_sound(app: &AppHandle) -> String {
    config_path(app)
        .and_then(|path| match config::load(&path) {
            Ok(config) => Some(config.notifications_sound),
            Err(_) => None,
        })
        .unwrap_or_else(|| "default".to_string())
}

/// Whether this device wants notifications, read fresh so the switch is live.
fn enabled(app: &AppHandle) -> bool {
    config_path(app)
        .and_then(|path| match config::load(&path) {
            Ok(config) => Some(config.notifications_enabled),
            Err(error) => {
                eprintln!(
                    "warning: failed to read {}: {error}; keeping notifications on",
                    path.display()
                );
                None
            }
        })
        .unwrap_or(true)
}

/// Whether the window the event belongs to is out of sight right now.
///
/// An unreadable window state counts as shown: a notification the user can
/// already see is worse than one that was never sent. A window that is gone
/// counts as hidden — its work still settled, and the tray is the way back.
fn visibility(app: &AppHandle, label: &str) -> Visibility {
    let Some(window) = app.get_webview_window(label) else {
        return Visibility::Hidden;
    };
    let hidden =
        matches!(window.is_visible(), Ok(false)) || matches!(window.is_minimized(), Ok(true));
    if hidden {
        Visibility::Hidden
    } else {
        Visibility::Shown
    }
}

/// The device's configuration file, which every window shares (ADR-0089).
///
/// Read from the window registry rather than a command's state, because a
/// notification can fire while no window has a command in flight.
fn config_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.try_state::<sessions::Sessions>()
        .map(|sessions| sessions.paths().config_path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_window_gets_the_notification() {
        assert!(wants_notification(true, Visibility::Hidden));
    }

    #[test]
    fn a_visible_window_does_not() {
        // The user is looking at the result; a toast would be noise.
        assert!(!wants_notification(true, Visibility::Shown));
    }

    #[test]
    fn the_switch_turns_notifications_off() {
        assert!(!wants_notification(false, Visibility::Hidden));
        assert!(!wants_notification(false, Visibility::Shown));
    }

    #[test]
    fn notification_sounds_map_to_platform_names() {
        assert_eq!(sound_for("default"), NotificationSound::Default);
        assert_eq!(sound_for("silent"), NotificationSound::Silent);
        assert_eq!(sound_for("ping"), NotificationSound::Named("Ping"));
        assert_eq!(sound_for("unknown"), NotificationSound::Default);
        assert!(sound_name(NotificationSound::Silent).is_none());
        assert!(sound_name(NotificationSound::Default).is_some());
        assert_eq!(sound_name(NotificationSound::Named("Ping")), Some("Ping"));
    }

    #[test]
    fn agent_replies_are_notified_but_user_messages_are_not() {
        let channel_id = cowbot_core::channel::ChannelId::new("channel-1");
        let agent = cowbot_core::channel::ChannelMessage::new(
            channel_id.clone(),
            cowbot_core::channel::Sender::Agent(cowbot_core::agent::AgentId::new("agent-1")),
            "Here is the answer",
        );
        assert!(is_agent_reply(&agent));
        let user = cowbot_core::channel::ChannelMessage::new(
            channel_id,
            cowbot_core::channel::Sender::User("user-1".to_string()),
            "question",
        );
        assert!(!is_agent_reply(&user));
    }

    #[test]
    fn preview_text_collapses_and_caps_replies() {
        assert_eq!(preview_text("  one\n  two  "), "one two");
        let long = "a".repeat(NOTIFICATION_BODY_LIMIT + 20);
        let preview = preview_text(&long);
        assert!(preview.ends_with('…'));
        assert_eq!(preview.chars().count(), NOTIFICATION_BODY_LIMIT + 1);
    }
}
