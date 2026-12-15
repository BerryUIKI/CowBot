//! Self-hosted server mode.
//!
//! Phase 2 milestone 2.1 starts here: an HTTP surface over the same
//! `cowbot-store` database the desktop uses, with password accounts, opaque
//! bearer sessions, and a workspace-bootstrapped owner (ADR-0043).
//!
//! The server deliberately reuses the local schema and repositories. A team
//! deployment is the same data model reachable over the network, not a second
//! one; `cowbot-client`'s remote mode is the later milestone that speaks this
//! API.

pub mod adapters;
pub mod api;
pub mod auth;
pub mod automations;
pub mod automations_api;
pub mod channels;
pub mod config;
pub mod conversation_list;
pub mod conversations;
pub mod credits;
pub mod error;
pub mod integration_startup;
pub mod integrations;
pub mod memory;
pub mod packages;
pub mod router;
pub mod snapshots;
pub mod stream;
pub mod tasks;
pub mod templates;
pub mod tokens;
pub mod turn_executor;
pub mod turns;
pub mod webhooks;
pub mod workspaces;

pub use auth::{AuthService, AuthenticatedUser, IssuedSession};
pub use config::ServerConfig;
pub use config::ServerProfile;
pub use error::ApiError;
pub use router::{app, AppState};
pub use turn_executor::TurnExecutor;
