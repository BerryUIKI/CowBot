//! One derived status per session and the unread state behind the bell
//! (ADR-0093).
//!
//! A session is a direct chat, a group channel, a user-created conversation,
//! or a task run shown next to them. Its status is derived from rows that
//! already exist — pending approvals, assignment states, and when the session
//! last settled — so there is no new detection machinery.
//!
//! "Needs you" is the only status a surface tints, because it is the only one
//! that asks the user to act.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::AgentId;
use crate::assignment::{AssignmentEventKind, AssignmentStatus};
use crate::channel::{ChannelId, ChannelMessage, Sender};
use crate::conversation::TurnId;
use crate::event::EventPayload;
use crate::turn::TurnEvent;

/// How long a settled session stays "done" or "blocked" before going quiet.
///
/// A session that finished longer ago than this reads as "idle" until
/// something new happens.
pub const SESSION_DONE_GRACE_SECONDS: i64 = 120;

/// One derived status per session (ADR-0093).
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// An agent is running, queued, or streaming a reply.
    Working,
    /// An approval is pending or an assignment is parked on a question.
    NeedsYou,
    /// A reply or run settled recently without a failure.
    Done,
    /// The last settle failed or was cancelled.
    Blocked,
    /// Nothing happened recently.
    Idle,
}

impl SessionStatus {
    /// Every status, in the order a person acts on them.
    pub const ALL: [Self; 5] = [
        Self::NeedsYou,
        Self::Working,
        Self::Done,
        Self::Blocked,
        Self::Idle,
    ];

    /// The serialized form, matching `serde`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::NeedsYou => "needs_you",
            Self::Done => "done",
            Self::Blocked => "blocked",
            Self::Idle => "idle",
        }
    }

    /// Parse the serialized form, returning `None` for anything else.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "working" => Some(Self::Working),
            "needs_you" => Some(Self::NeedsYou),
            "done" => Some(Self::Done),
            "blocked" => Some(Self::Blocked),
            "idle" => Some(Self::Idle),
            _ => None,
        }
    }

    /// Whether this status asks the user to act.
    pub fn needs_you(self) -> bool {
        self == Self::NeedsYou
    }

    /// Whether the session has live or unaddressed work.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Working | Self::NeedsYou)
    }
}

/// The signals one session's status is derived from.
///
/// Everything here is read from existing rows or the event stream; nothing is
/// persisted except the read marker and the mute switch (see [`SessionFlags`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionStatusInput {
    /// A turn is streaming in this session right now.
    pub streaming: bool,
    /// Pending approvals for tasks owned by this session.
    pub pending_approvals: u32,
    /// Assignments waiting on a human or parked on `needs_input`.
    pub parked_assignments: u32,
    /// Assignments running or resuming.
    pub running_assignments: u32,
    /// Assignments queued but not yet started.
    pub queued_assignments: u32,
    /// Assignments that failed or were cancelled.
    pub failed_assignments: u32,
    /// Assignments that completed.
    pub completed_assignments: u32,
    /// When the session last settled: the latest terminal assignment, a
    /// message, or a status transition.
    pub last_activity: Option<DateTime<Utc>>,
    /// Whether the latest settle was a failure or a cancellation.
    pub last_failed: bool,
}

/// Derive one session's status (ADR-0093).
///
/// Precedence: **needs you** (a pending approval or a parked assignment) over
/// **working** (a streaming turn, or running or queued assignments), then a
/// settle within [`SESSION_DONE_GRACE_SECONDS`] — **blocked** when it failed or
/// was cancelled, **done** otherwise — and **idle** when nothing is live or
/// recent.
pub fn derive_session_status(input: &SessionStatusInput, now: DateTime<Utc>) -> SessionStatus {
    if input.pending_approvals > 0 || input.parked_assignments > 0 {
        return SessionStatus::NeedsYou;
    }
    if input.streaming || input.running_assignments > 0 || input.queued_assignments > 0 {
        return SessionStatus::Working;
    }
    let recent = input
        .last_activity
        .is_some_and(|at| (now - at).num_seconds() <= SESSION_DONE_GRACE_SECONDS);
    if !recent {
        return SessionStatus::Idle;
    }
    if input.last_failed {
        return SessionStatus::Blocked;
    }
    if input.completed_assignments > 0 || input.failed_assignments > 0 {
        return SessionStatus::Done;
    }
    SessionStatus::Idle
}

/// Add one assignment's state to the counts for a session.
pub fn count_assignment(input: &mut SessionStatusInput, status: AssignmentStatus) {
    match status {
        AssignmentStatus::Queued => input.queued_assignments += 1,
        AssignmentStatus::Running | AssignmentStatus::Resume => input.running_assignments += 1,
        AssignmentStatus::Waiting | AssignmentStatus::NeedsInput => input.parked_assignments += 1,
        AssignmentStatus::Completed => input.completed_assignments += 1,
        AssignmentStatus::Failed | AssignmentStatus::Cancelled => input.failed_assignments += 1,
    }
}

/// The event a timeline shows when a channel was opened: the unread marker is
/// cleared and the status returns to what the rows say.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRead {
    pub channel_id: ChannelId,
    /// When the user last opened the session, so a reload keeps it read.
    pub read_at: DateTime<Utc>,
}

/// The channel id a workspace-wide mute flag is stored under (ADR-0093).
///
/// It cannot collide with a real channel id (those are UUIDs), so the same
/// per-session state file carries the workspace mute without a second file.
pub const WORKSPACE_MUTE_KEY: &str = "*";

/// Whether a workspace-wide mute applies on top of a session's own flag.
pub fn effective_muted(workspace_muted: bool, session_muted: bool) -> bool {
    workspace_muted || session_muted
}

/// The persisted, device-local parts of a session's state (ADR-0093).
///
/// The status itself is derived; only the read marker and the per-session mute
/// switch are stored, because they describe what this person has already
/// looked at and silenced.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFlags {
    /// The session this state describes.
    #[serde(default)]
    pub channel_id: String,
    /// Whether replies in this session do not raise the unread bell or notify.
    #[serde(default)]
    pub muted: bool,
    /// When this user last opened the session; a reply after it is unread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read_at: Option<DateTime<Utc>>,
}

impl SessionFlags {
    /// Whether a message posted at `at` counts as unread for this user.
    pub fn is_unread_at(&self, at: DateTime<Utc>) -> bool {
        match self.last_read_at {
            Some(read) => at > read,
            None => true,
        }
    }
}

/// Whether a message is a reply that should mark a session unread and notify.
///
/// Only an agent's reply counts: the user's own messages and system notices
/// are not news to the person who caused them.
pub fn message_marks_unread(message: &ChannelMessage) -> bool {
    matches!(message.sender, Sender::Agent(_))
}

/// Whether a sender is an agent's reply.
pub fn is_agent_sender(sender: &Sender) -> bool {
    matches!(sender, Sender::Agent(_))
}

/// The session a turn event belongs to, when it names one.
///
/// A conversation turn names its channel; a task turn names a run, which has
/// no channel of its own until the task is looked up, so it is `None`.
pub fn turn_channel(event: &TurnEvent) -> Option<ChannelId> {
    match event {
        TurnEvent::TurnStarted { target, .. } => match target {
            crate::turn::TurnTarget::Conversation { channel_id, .. } => Some(channel_id.clone()),
            crate::turn::TurnTarget::Task { .. } => None,
        },
        _ => None,
    }
}

/// The channel an event belongs to, when it names one directly.
pub fn event_channel(event: &EventPayload) -> Option<ChannelId> {
    match event {
        EventPayload::MessagePosted(message) => Some(message.channel_id.clone()),
        EventPayload::ConversationRouted(turn) => Some(turn.channel_id.clone()),
        EventPayload::Turn(turn) => turn_channel(turn),
        EventPayload::UserPrompt { channel_id, .. } => Some(channel_id.clone()),
        _ => None,
    }
}

/// The status one event would put its session in, for live updates.
///
/// `None` for events that do not say what a session is doing; the stored rows
/// still decide after a reload.
pub fn status_after_event(event: &EventPayload) -> Option<SessionStatus> {
    match event {
        EventPayload::Turn(turn) => Some(match turn {
            TurnEvent::TurnStarted { .. }
            | TurnEvent::TextDelta { .. }
            | TurnEvent::ReasoningDelta { .. }
            | TurnEvent::ToolCallStarted { .. }
            | TurnEvent::ToolCallFinished { .. } => SessionStatus::Working,
            TurnEvent::ApprovalRequired { .. } => SessionStatus::NeedsYou,
            TurnEvent::TurnDone { .. } => SessionStatus::Done,
            TurnEvent::TurnError { .. } => SessionStatus::Blocked,
        }),
        EventPayload::ApprovalRequested { .. } => Some(SessionStatus::NeedsYou),
        EventPayload::ApprovalDecided { .. } => Some(SessionStatus::Working),
        EventPayload::AssignmentUpdated { status, kind, .. } => {
            Some(assignment_status_after(*status, *kind))
        }
        EventPayload::TaskCompleted { .. } => Some(SessionStatus::Done),
        EventPayload::TaskFailed { .. } => Some(SessionStatus::Blocked),
        EventPayload::MessagePosted(message) => Some(if message_marks_unread(message) {
            SessionStatus::Done
        } else {
            SessionStatus::Working
        }),
        EventPayload::ConversationRouted(_) => Some(SessionStatus::Working),
        _ => None,
    }
}

fn assignment_status_after(status: AssignmentStatus, _kind: AssignmentEventKind) -> SessionStatus {
    match status {
        AssignmentStatus::Running | AssignmentStatus::Resume | AssignmentStatus::Queued => {
            SessionStatus::Working
        }
        AssignmentStatus::Waiting | AssignmentStatus::NeedsInput => SessionStatus::NeedsYou,
        AssignmentStatus::Completed => SessionStatus::Done,
        AssignmentStatus::Failed | AssignmentStatus::Cancelled => SessionStatus::Blocked,
    }
}

/// Whether a turn id belongs to a conversation answered by one of `agents`.
pub fn turn_is_for(agent_ids: &[AgentId], agent: &AgentId) -> bool {
    agent_ids.iter().any(|candidate| candidate == agent)
}

/// The turn id an unread reply attaches to, for callers keying live state.
pub fn unread_turn_key(channel_id: &ChannelId, turn_id: &TurnId) -> String {
    format!("{}:{}", channel_id.0, turn_id.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn needs_you_wins_over_working() {
        let now = Utc::now();
        let input = SessionStatusInput {
            streaming: true,
            running_assignments: 1,
            pending_approvals: 1,
            ..Default::default()
        };
        assert_eq!(derive_session_status(&input, now), SessionStatus::NeedsYou);
        assert!(SessionStatus::NeedsYou.needs_you());
        assert!(SessionStatus::NeedsYou.is_active());
        assert!(!SessionStatus::Working.needs_you());
        let parked = SessionStatusInput {
            parked_assignments: 1,
            ..Default::default()
        };
        assert_eq!(derive_session_status(&parked, now), SessionStatus::NeedsYou);
    }

    #[test]
    fn working_while_turns_or_assignments_run() {
        let now = Utc::now();
        for input in [
            SessionStatusInput {
                streaming: true,
                ..Default::default()
            },
            SessionStatusInput {
                running_assignments: 2,
                ..Default::default()
            },
            SessionStatusInput {
                queued_assignments: 1,
                ..Default::default()
            },
        ] {
            assert_eq!(derive_session_status(&input, now), SessionStatus::Working);
        }
    }

    #[test]
    fn a_recent_complete_is_done_then_idle() {
        let now = Utc::now();
        let recent = SessionStatusInput {
            last_activity: Some(now - Duration::seconds(10)),
            completed_assignments: 1,
            ..Default::default()
        };
        assert_eq!(derive_session_status(&recent, now), SessionStatus::Done);
        let old = SessionStatusInput {
            last_activity: Some(now - Duration::seconds(SESSION_DONE_GRACE_SECONDS + 1)),
            ..recent
        };
        assert_eq!(derive_session_status(&old, now), SessionStatus::Idle);
        assert_eq!(
            derive_session_status(&SessionStatusInput::default(), now),
            SessionStatus::Idle
        );
    }

    #[test]
    fn a_recent_failure_is_blocked_then_idle() {
        let now = Utc::now();
        let failed = SessionStatusInput {
            last_activity: Some(now - Duration::seconds(5)),
            failed_assignments: 1,
            last_failed: true,
            ..Default::default()
        };
        assert_eq!(derive_session_status(&failed, now), SessionStatus::Blocked);
        let old = SessionStatusInput {
            last_activity: Some(now - Duration::seconds(SESSION_DONE_GRACE_SECONDS + 5)),
            ..failed
        };
        assert_eq!(derive_session_status(&old, now), SessionStatus::Idle);
    }

    #[test]
    fn a_later_complete_clears_a_previous_failure() {
        let recent = SessionStatusInput {
            last_activity: Some(Utc::now()),
            completed_assignments: 1,
            failed_assignments: 1,
            last_failed: false,
            ..Default::default()
        };
        assert_eq!(
            derive_session_status(&recent, Utc::now()),
            SessionStatus::Done
        );
    }

    #[test]
    fn assignment_counts_and_names() {
        let mut input = SessionStatusInput::default();
        for status in [
            AssignmentStatus::Running,
            AssignmentStatus::Waiting,
            AssignmentStatus::NeedsInput,
            AssignmentStatus::Queued,
            AssignmentStatus::Completed,
            AssignmentStatus::Failed,
        ] {
            count_assignment(&mut input, status);
        }
        assert_eq!(input.running_assignments, 1);
        assert_eq!(input.parked_assignments, 2);
        assert_eq!(input.queued_assignments, 1);
        assert_eq!(input.completed_assignments, 1);
        assert_eq!(input.failed_assignments, 1);
        for status in [
            SessionStatus::Working,
            SessionStatus::NeedsYou,
            SessionStatus::Done,
            SessionStatus::Blocked,
            SessionStatus::Idle,
        ] {
            assert_eq!(SessionStatus::parse(status.as_str()), Some(status));
            let json = serde_json::to_string(&status).unwrap();
            assert_eq!(json, format!("\"{}\"", status.as_str()));
        }
        assert_eq!(SessionStatus::parse("other"), None);
    }

    #[test]
    fn events_map_to_session_states_and_channels() {
        let channel_id = ChannelId::new("channel-1");
        let turn_id = TurnId::random();
        let started = EventPayload::Turn(TurnEvent::TurnStarted {
            turn_id: turn_id.clone(),
            target: crate::turn::TurnTarget::Conversation {
                channel_id: channel_id.clone(),
                agent_id: AgentId::new("agent-1"),
                message_id: "message-1".into(),
            },
            agent_ids: vec![AgentId::new("agent-1")],
        });
        assert_eq!(event_channel(&started), Some(channel_id.clone()));
        assert_eq!(status_after_event(&started), Some(SessionStatus::Working));
        assert_eq!(
            status_after_event(&EventPayload::Turn(TurnEvent::TurnDone {
                turn_id,
                message: "done".into(),
                stopped: false,
            })),
            Some(SessionStatus::Done)
        );
        assert_eq!(
            status_after_event(&EventPayload::Turn(TurnEvent::TurnError {
                turn_id: TurnId::random(),
                error: "boom".into(),
                partial: String::new(),
            })),
            Some(SessionStatus::Blocked)
        );
        assert_eq!(
            status_after_event(&EventPayload::AssignmentUpdated {
                assignment_id: crate::assignment::AssignmentId::new("a"),
                task_id: crate::task::TaskId::new("t"),
                status: AssignmentStatus::NeedsInput,
                kind: AssignmentEventKind::NeedsInput,
                detail: None,
            }),
            Some(SessionStatus::NeedsYou)
        );
        let reply = ChannelMessage::new(
            channel_id.clone(),
            Sender::Agent(AgentId::new("agent-1")),
            "hello",
        );
        assert!(message_marks_unread(&reply));
        assert_eq!(
            status_after_event(&EventPayload::MessagePosted(reply)),
            Some(SessionStatus::Done)
        );
        let user = ChannelMessage::new(channel_id.clone(), Sender::User("u".into()), "hi");
        assert!(!message_marks_unread(&user));
        assert_eq!(
            status_after_event(&EventPayload::MessagePosted(user)),
            Some(SessionStatus::Working)
        );
        assert_eq!(
            status_after_event(&EventPayload::SystemNotice {
                message: "x".into()
            }),
            None
        );
        assert!(turn_is_for(
            &[AgentId::new("a"), AgentId::new("b")],
            &AgentId::new("b")
        ));
        assert_eq!(
            unread_turn_key(&channel_id, &TurnId::new("turn-1")),
            "channel-1:turn-1"
        );
    }

    #[test]
    fn workspace_mute_applies_on_top_of_a_session_flag() {
        assert!(effective_muted(true, false));
        assert!(effective_muted(false, true));
        assert!(effective_muted(true, true));
        assert!(!effective_muted(false, false));
        assert_eq!(SessionStatus::ALL.len(), 5);
        assert_eq!(SessionStatus::ALL[0], SessionStatus::NeedsYou);
        assert_eq!(WORKSPACE_MUTE_KEY, "*");
    }

    #[test]
    fn an_agent_reply_channel_is_reported_from_the_event() {
        let channel_id = ChannelId::new("channel-1");
        let reply = ChannelMessage::new(
            channel_id.clone(),
            Sender::Agent(AgentId::new("agent-1")),
            "hi",
        );
        assert_eq!(
            event_channel(&EventPayload::MessagePosted(reply)),
            Some(channel_id)
        );
        assert_eq!(
            event_channel(&EventPayload::SystemNotice {
                message: "x".into()
            }),
            None
        );
    }

    #[test]
    fn unread_flags_follow_the_read_marker() {
        let read_at = Utc::now();
        let flags = SessionFlags {
            channel_id: "channel-1".to_string(),
            muted: false,
            last_read_at: Some(read_at),
        };
        assert!(!flags.is_unread_at(read_at));
        assert!(!flags.is_unread_at(read_at - Duration::seconds(1)));
        assert!(flags.is_unread_at(read_at + Duration::seconds(1)));
        assert!(SessionFlags::default().is_unread_at(read_at - Duration::hours(1)));
        let json = serde_json::to_string(&flags).unwrap();
        let back: SessionFlags = serde_json::from_str(&json).unwrap();
        assert_eq!(back, flags);
        let legacy: SessionFlags = serde_json::from_str("{}").unwrap();
        assert!(!legacy.muted);
        assert_eq!(legacy.last_read_at, None);
    }
}
