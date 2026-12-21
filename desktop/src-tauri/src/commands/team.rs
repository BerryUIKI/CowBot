//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

#[tauri::command]
pub async fn list_agents(state: Session) -> Result<Vec<AgentProfile>, String> {
    state
        .client
        .list_agents()
        .await
        .map_err(|error| error.to_string())
}

/// Everyone in the current workspace, with their role.
#[tauri::command]
pub async fn get_members(state: Session) -> Result<Vec<MemberView>, String> {
    state
        .client
        .list_members()
        .await
        .map_err(|error| error.to_string())
}

/// Change a member's role. The server decides whether this caller may.
#[tauri::command]
pub async fn set_member_role(
    state: Session,
    user_id: String,
    role: Role,
) -> Result<MemberView, String> {
    state
        .client
        .set_member_role(&UserId::new(user_id), role)
        .await
        .map_err(|error| error.to_string())
}

/// Remove a member from the workspace. Their account and history stay.
#[tauri::command]
pub async fn remove_member(state: Session, user_id: String) -> Result<(), String> {
    state
        .client
        .remove_member(&UserId::new(user_id))
        .await
        .map_err(|error| error.to_string())
}

/// Invitations that are still redeemable, without their tokens.
#[tauri::command]
pub async fn list_invites(state: Session) -> Result<Vec<InviteView>, String> {
    state
        .client
        .list_invites()
        .await
        .map_err(|error| error.to_string())
}

/// Mint an invitation and return its token. This is the only copy of it.
#[tauri::command]
pub async fn create_invite(state: Session, role: Role) -> Result<InviteGrant, String> {
    state
        .client
        .create_invite(role)
        .await
        .map_err(|error| error.to_string())
}

/// Cancel an invitation nobody has redeemed yet.
#[tauri::command]
pub async fn revoke_invite(state: Session, invite_id: String) -> Result<(), String> {
    state
        .client
        .revoke_invite(&invite_id)
        .await
        .map_err(|error| error.to_string())
}

/// Join a workspace this account was invited to, without leaving the current
/// one. The screen offers the new workspace in its picker afterwards; switching
/// to it is the existing restart-into-it path.
#[tauri::command]
pub async fn accept_invite(state: Session, token: String) -> Result<ServerWorkspaceView, String> {
    let joined = state
        .client
        .accept_invite(&token)
        .await
        .map_err(|error| error.to_string())?;
    Ok(ServerWorkspaceView {
        id: joined.id,
        name: joined.name,
        role: joined.role,
    })
}

#[tauri::command]
pub async fn update_agent(
    state: Session,
    agent_id: String,
    name: String,
    role: String,
    tools: Vec<String>,
    // Omitted keeps the agent's current picture; an empty string removes it.
    avatar: Option<String>,
) -> Result<AgentProfile, String> {
    state
        .client
        .update_agent(&AgentUpdate {
            id: AgentId::new(agent_id),
            name,
            role,
            tools,
            avatar,
        })
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn list_available_tools(state: Session) -> Vec<ToolDefinition> {
    state.tools.definitions()
}

#[tauri::command]
pub async fn list_templates(state: Session) -> Result<Vec<TemplateDocument>, String> {
    state
        .client
        .list_templates()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn instantiate_agents(
    state: Session,
    template_id: String,
) -> Result<Vec<AgentProfile>, String> {
    state
        .client
        .instantiate_agents(&template_id)
        .await
        .map_err(|error| error.to_string())
}

/// Project and base branch chosen for a worktree task.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeSelection {
    pub project_id: String,
    pub base_branch: String,
}
