//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

#[tauri::command]
pub async fn list_integrations(state: Session) -> Result<Vec<IntegrationView>, String> {
    state
        .client
        .list_integrations()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn create_integration(
    state: Session,
    kind: String,
    label: String,
    config: serde_json::Value,
) -> Result<IntegrationView, String> {
    let kind = kind
        .parse::<IntegrationKind>()
        .map_err(|_| format!("'{kind}' is not a known integration kind"))?;
    state
        .client
        .create_integration(&NewIntegrationRequest {
            kind,
            label,
            config,
        })
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn revoke_integration(state: Session, integration_id: String) -> Result<(), String> {
    state
        .client
        .revoke_integration(&IntegrationId::new(integration_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_integration_bindings(
    state: Session,
    integration_id: String,
) -> Result<Vec<BindingView>, String> {
    state
        .client
        .list_integration_bindings(&IntegrationId::new(integration_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn bind_integration_channel(
    state: Session,
    integration_id: String,
    external_id: String,
    channel_id: String,
    agent_id: Option<String>,
) -> Result<BindingView, String> {
    state
        .client
        .bind_integration_channel(
            &IntegrationId::new(integration_id),
            &NewBinding {
                external_id,
                channel_id: ChannelId::new(channel_id),
                agent_id: agent_id.map(AgentId::new),
            },
        )
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn unbind_integration_channel(
    state: Session,
    integration_id: String,
    external_id: String,
) -> Result<(), String> {
    state
        .client
        .unbind_integration_channel(&IntegrationId::new(integration_id), &external_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_integration_askers(
    state: Session,
    integration_id: String,
    external_id: String,
) -> Result<Vec<AskerView>, String> {
    state
        .client
        .list_integration_askers(&IntegrationId::new(integration_id), &external_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn add_integration_asker(
    state: Session,
    integration_id: String,
    external_id: String,
    user_id: String,
) -> Result<Vec<AskerView>, String> {
    state
        .client
        .add_integration_asker(
            &IntegrationId::new(integration_id),
            &external_id,
            &UserId::new(user_id),
        )
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn remove_integration_asker(
    state: Session,
    integration_id: String,
    external_id: String,
    user_id: String,
) -> Result<Vec<AskerView>, String> {
    state
        .client
        .remove_integration_asker(
            &IntegrationId::new(integration_id),
            &external_id,
            &UserId::new(user_id),
        )
        .await
        .map_err(|error| error.to_string())
}
