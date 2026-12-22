//! Conversation service integration tests (ADR-0030, ADR-0032).
//!
//! Split into fixtures, single-agent/compaction, and group modules by the
//! source ratchet (ADR-0095). The parts are included into one test crate so
//! shared fakes and helpers need no visibility plumbing.

use async_trait::async_trait;
use cowbot_agent::StandardRoles;
use cowbot_bus::EventBus;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::channel::{Channel, ChannelMessage, Sender};
use cowbot_core::conversation::{
    compaction_split_by, ContextEntry, ContextEntryKind, ContextEventKind, ContextRole,
    ConversationMode, ConversationSettingsUpdate, RouteSource,
};
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::task::TaskSource;
use cowbot_core::usage::{TokenSource, TokenUsage, MESSAGE_OVERHEAD_TOKENS};
use cowbot_llm::{ChatCompletionRequest, ChatCompletionResponse, LlmProvider};
use cowbot_service::{
    bootstrap_local, ChannelAgentService, ChannelService, ChannelTurnOptions, ConversationService,
    ParticipantCapacity,
};
use cowbot_store::Store;
use cowbot_tools::ToolRegistry;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Barrier, Notify};

include!("conversations/fixtures.inc");
include!("conversations/single.inc");
include!("conversations/group.inc");
