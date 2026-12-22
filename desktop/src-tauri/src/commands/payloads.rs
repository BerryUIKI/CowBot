//! Run and channel-reply event payloads shared by command modules, split from
//! `commands.rs` for the source ratchet (ADR-0095).

use super::*;

/// Payload emitted on `cowbot-run-finished` when a crew run settles.
#[derive(Debug, Clone, Serialize)]
pub struct RunFinished {
    pub task_id: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// Payload emitted on `cowbot-channel-reply` when a channel turn settles.
#[derive(Debug, Clone, Serialize)]
pub struct ChannelReplyFinished {
    pub message_id: String,
    pub reply_count: usize,
    pub error: Option<String>,
    /// Group responders whose answer was posted.
    pub replied: Vec<String>,
    /// Group responders whose task failed.
    pub failed: Vec<String>,
    /// Group responders skipped because their branch was full.
    pub skipped: Vec<String>,
    /// Responders selected by mention, router, or default resolution.
    pub selected: Vec<String>,
    /// Route source of a group turn (`mention`, `router`, `default`, ...).
    pub route: Option<String>,
    /// Persisted group turn row.
    pub turn_id: Option<String>,
}
