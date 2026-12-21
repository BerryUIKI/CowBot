//! Wire response shapes for the remote client (ADR-0045).

use super::*;

/// The wallet page the server sends.
#[derive(Debug, Deserialize)]
pub(super) struct CreditPageBody {
    pub(super) credit: CreditView,
    pub(super) ledger: LedgerPageBody,
}

#[derive(Debug, Deserialize)]
pub(super) struct LedgerPageBody {
    pub(super) total: u64,
    pub(super) data: Vec<LedgerEntryBody>,
}

#[derive(Debug, Deserialize)]
pub(super) struct LedgerEntryBody {
    pub(super) id: String,
    pub(super) amount_usd: f64,
    pub(super) kind: String,
    #[serde(default)]
    pub(super) note: Option<String>,
    pub(super) created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RedeemBody {
    // Sent so a screen can say what the code was worth; the wallet itself comes
    // from the balance, which is the number the user acts on.
    #[allow(dead_code)]
    pub(super) amount_usd: f64,
    pub(super) balance_usd: f64,
}

/// The wire shape of an integration, as the server sends it.
#[derive(Debug, Deserialize)]
pub(super) struct IntegrationBody {
    pub(super) id: String,
    pub(super) workspace_id: String,
    pub(super) kind: IntegrationKind,
    pub(super) label: String,
    pub(super) created_at: chrono::DateTime<chrono::Utc>,
    pub(super) revoked_at: Option<chrono::DateTime<chrono::Utc>>,
    pub(super) supported: bool,
    pub(super) binding_count: usize,
}

impl From<IntegrationBody> for IntegrationView {
    fn from(body: IntegrationBody) -> Self {
        Self {
            id: IntegrationId::new(body.id),
            workspace_id: body.workspace_id,
            kind: body.kind,
            label: body.label,
            created_at: body.created_at,
            revoked_at: body.revoked_at,
            supported: body.supported,
            binding_count: body.binding_count,
        }
    }
}

/// One member as the server nests it. The user fields are flattened into
/// [`MemberView`] so the wire shape stays on this side of the trait.
#[derive(Debug, serde::Deserialize)]
pub(super) struct MemberBody {
    pub(super) user: MemberUserBody,
    pub(super) role: Role,
    #[serde(default)]
    pub(super) manageable: bool,
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct MemberUserBody {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) email: String,
}

impl From<MemberBody> for MemberView {
    fn from(body: MemberBody) -> Self {
        Self {
            user_id: UserId(body.user.id),
            name: body.user.name,
            email: body.user.email,
            role: body.role,
            manageable: body.manageable,
        }
    }
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct InviteSummaryBody {
    pub(super) id: String,
    pub(super) role: Role,
    pub(super) expires_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct InviteGrantBody {
    pub(super) id: String,
    pub(super) role: Role,
    pub(super) expires_at: chrono::DateTime<chrono::Utc>,
    pub(super) token: String,
}

/// The server's answer to a stop request.
#[derive(Debug, serde::Deserialize)]
pub(super) struct CancelTurnBody {
    pub(super) stopped: bool,
}

/// One workspace as the server states the caller's place in it.
#[derive(Debug, serde::Deserialize)]
pub(super) struct WorkspaceBody {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) role: Role,
}

#[derive(Debug, Deserialize)]
pub(super) struct BindingBody {
    pub(super) integration_id: String,
    pub(super) external_id: String,
    pub(super) channel_id: String,
    pub(super) agent_id: Option<String>,
    #[serde(default)]
    pub(super) health: Option<String>,
    #[serde(default)]
    pub(super) health_detail: Option<String>,
    #[serde(default)]
    pub(super) askers: Vec<AskerBody>,
}

#[derive(Debug, Deserialize)]
pub(super) struct AskerBody {
    pub(super) user_id: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) owner: bool,
}

impl From<AskerBody> for AskerView {
    fn from(body: AskerBody) -> Self {
        Self {
            user_id: UserId::new(body.user_id),
            name: body.name,
            owner: body.owner,
        }
    }
}

impl From<BindingBody> for BindingView {
    fn from(body: BindingBody) -> Self {
        Self {
            integration_id: IntegrationId::new(body.integration_id),
            external_id: body.external_id,
            channel_id: ChannelId::new(body.channel_id),
            agent_id: body.agent_id.map(AgentId),
            health: body.health.map(|status| BindingHealthView {
                status,
                detail: body.health_detail,
            }),
            askers: body.askers.into_iter().map(AskerView::from).collect(),
        }
    }
}

impl RemoteClient {
    pub(super) async fn set_archived(&self, task_id: &TaskId, archived: bool) -> CowResult<Task> {
        self.request(
            Method::POST,
            format!("/api/v1/tasks/{}/archive", task_id.0),
            Some(json!({ "archived": archived })),
        )
        .await
    }

    pub(super) async fn decide(
        &self,
        approval_id: &ApprovalId,
        approved: bool,
        for_session: bool,
    ) -> CowResult<Approval> {
        self.request(
            Method::POST,
            format!("/api/v1/approvals/{}/decide", approval_id.0),
            Some(json!({ "approved": approved, "for_session": for_session })),
        )
        .await
    }

    pub(super) async fn set_memory_status(&self, id: &str, action: &str) -> CowResult<MemoryEntry> {
        let path = self.workspace_path(&format!("/memory/entries/{id}/{action}"));
        self.request(Method::POST, path, None).await
    }
}

/// Percent-encode a query-string value.
///
/// The recall query is free text, so anything outside the unreserved set has
/// to be escaped before it reaches the URL.
pub(super) fn urlencode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*byte as char)
            }
            b' ' => encoded.push('+'),
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
}

/// A channel as the server sends it.
#[derive(Debug, serde::Deserialize)]
pub(super) struct ApiChannel {
    pub(super) id: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub(super) workspace_id: Option<String>,
    pub(super) name: String,
    pub(super) topic: String,
    pub(super) kind: String,
    pub(super) agent_id: Option<String>,
    pub(super) pinned: bool,
    pub(super) created_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    #[allow(dead_code)]
    pub(super) role: Option<String>,
}

impl ApiChannel {
    pub(super) fn into_channel(self) -> Channel {
        Channel {
            id: ChannelId(self.id),
            name: self.name,
            topic: self.topic,
            created_at: self.created_at,
            agent_id: self.agent_id.map(AgentId),
            pinned: self.pinned,
            kind: parse_kind(&self.kind),
        }
    }
}

/// A conversation as the server lists it, mapped onto the client summary.
#[derive(Debug, serde::Deserialize)]
pub(super) struct ServerConversationSummary {
    pub(super) channel: ApiChannel,
    pub(super) settings: ConversationSettings,
    pub(super) participants: Vec<AgentProfile>,
}

impl ServerConversationSummary {
    pub(super) fn into_summary(self) -> crate::ConversationSummary {
        crate::ConversationSummary {
            channel: self.channel.into_channel(),
            settings: self.settings,
            participants: self.participants,
        }
    }
}

pub(super) fn approval_level_name(level: ApprovalLevel) -> &'static str {
    match level {
        ApprovalLevel::Ask => "ask",
        ApprovalLevel::AcceptEdits => "accept-edits",
        ApprovalLevel::SafeAuto => "safe-auto",
        ApprovalLevel::PlanOnly => "plan-only",
        ApprovalLevel::Trusted => "trusted",
    }
}

pub(super) fn parse_kind(value: &str) -> ChannelKind {
    match value {
        "direct" => ChannelKind::Direct,
        "conversation" => ChannelKind::Conversation,
        _ => ChannelKind::Channel,
    }
}
