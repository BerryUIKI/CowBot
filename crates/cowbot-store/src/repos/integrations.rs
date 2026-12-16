//! Persistence for IM integrations, their bindings, principals, and dedupe
//! rows (ADR-0056).
//!
//! Configuration is deliberately behind its own method. Every other read here
//! returns a record without the bot token, so a caller cannot leak a credential
//! by serializing what it listed.

use chrono::Utc;
use cowbot_core::agent::AgentId;
use cowbot_core::channel::ChannelId;
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::{UserId, WorkspaceId};
use cowbot_core::integration::{
    IntegrationBinding, IntegrationId, IntegrationKind, IntegrationPrincipal, IntegrationRecord,
    NewIntegration,
};
use cowbot_core::task::AskerAttribution;

use crate::error::{db, parse_datetime, parse_optional_datetime};
use crate::store::Store;

#[derive(sqlx::FromRow)]
struct IntegrationRow {
    id: String,
    workspace_id: String,
    kind: String,
    label: String,
    created_at: String,
    revoked_at: Option<String>,
}

impl IntegrationRow {
    fn into_domain(self) -> CowResult<IntegrationRecord> {
        let kind = self
            .kind
            .parse::<IntegrationKind>()
            .map_err(|_| CowError::Storage(format!("unknown integration kind '{}'", self.kind)))?;
        Ok(IntegrationRecord {
            id: IntegrationId(self.id),
            workspace_id: WorkspaceId(self.workspace_id),
            kind,
            label: self.label,
            created_at: parse_datetime(&self.created_at)?,
            revoked_at: parse_optional_datetime(self.revoked_at.as_deref())?,
        })
    }
}

#[derive(sqlx::FromRow)]
struct BindingRow {
    integration_id: String,
    external_id: String,
    channel_id: String,
    agent_id: Option<String>,
}

impl BindingRow {
    fn into_domain(self) -> IntegrationBinding {
        IntegrationBinding {
            integration_id: IntegrationId(self.integration_id),
            external_id: self.external_id,
            channel_id: ChannelId(self.channel_id),
            agent_id: self.agent_id.map(AgentId),
        }
    }
}

#[derive(sqlx::FromRow)]
struct PrincipalRow {
    integration_id: String,
    external_id: String,
    user_id: String,
    display_name: String,
}

impl PrincipalRow {
    fn into_domain(self) -> IntegrationPrincipal {
        IntegrationPrincipal {
            integration_id: IntegrationId(self.integration_id),
            external_id: self.external_id,
            user_id: UserId(self.user_id),
            display_name: self.display_name,
        }
    }
}

const INTEGRATION_COLUMNS: &str = "id, workspace_id, kind, label, created_at, revoked_at";
const BINDING_COLUMNS: &str = "integration_id, external_id, channel_id, agent_id";
const PRINCIPAL_COLUMNS: &str = "integration_id, external_id, user_id, display_name";

impl Store {
    /// Record a new IM connection.
    pub async fn create_integration(&self, integration: &NewIntegration) -> CowResult<()> {
        sqlx::query(
            "INSERT INTO integrations (id, workspace_id, kind, label, config, created_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&integration.id.0)
        .bind(&integration.workspace_id.0)
        .bind(integration.kind.as_str())
        .bind(&integration.label)
        .bind(&integration.config)
        .bind(integration.created_at.to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }

    /// One connection, without its configuration.
    pub async fn get_integration(
        &self,
        id: &IntegrationId,
    ) -> CowResult<Option<IntegrationRecord>> {
        let row = sqlx::query_as::<_, IntegrationRow>(&format!(
            "SELECT {INTEGRATION_COLUMNS} FROM integrations WHERE id = ?"
        ))
        .bind(&id.0)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        row.map(IntegrationRow::into_domain).transpose()
    }

    /// Every connection in a workspace, newest last.
    ///
    /// Revoked rows are included: an operator needs to see what was retired.
    /// [`Store::list_active_integrations`] is what a supervisor starts.
    pub async fn list_integrations(
        &self,
        workspace_id: &WorkspaceId,
    ) -> CowResult<Vec<IntegrationRecord>> {
        let rows = sqlx::query_as::<_, IntegrationRow>(&format!(
            "SELECT {INTEGRATION_COLUMNS} FROM integrations
             WHERE workspace_id = ? ORDER BY created_at"
        ))
        .bind(&workspace_id.0)
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        rows.into_iter().map(IntegrationRow::into_domain).collect()
    }

    /// Every connection a supervisor should run.
    pub async fn list_active_integrations(
        &self,
        workspace_id: &WorkspaceId,
    ) -> CowResult<Vec<IntegrationRecord>> {
        Ok(self
            .list_integrations(workspace_id)
            .await?
            .into_iter()
            .filter(IntegrationRecord::is_active)
            .collect())
    }

    /// The adapter configuration of one connection.
    ///
    /// Named for what it returns so a caller cannot pick it up by accident. The
    /// only intended caller is the adapter being started; nothing on a read path
    /// should reach it.
    pub async fn integration_config(&self, id: &IntegrationId) -> CowResult<Option<String>> {
        sqlx::query_scalar::<_, String>("SELECT config FROM integrations WHERE id = ?")
            .bind(&id.0)
            .fetch_optional(self.pool())
            .await
            .map_err(db)
    }

    /// Retire a connection. Its bindings and principals stay, so an operator can
    /// read what it was bound to after the fact.
    pub async fn revoke_integration(&self, id: &IntegrationId) -> CowResult<bool> {
        let result = sqlx::query(
            "UPDATE integrations SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(&id.0)
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(result.rows_affected() > 0)
    }

    /// Bind an external conversation to a channel, replacing an existing binding
    /// for that conversation.
    pub async fn bind_integration_channel(&self, binding: &IntegrationBinding) -> CowResult<()> {
        sqlx::query(
            "INSERT INTO integration_channels (integration_id, external_id, channel_id, agent_id)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(integration_id, external_id) DO UPDATE SET
                channel_id = excluded.channel_id,
                agent_id = excluded.agent_id",
        )
        .bind(&binding.integration_id.0)
        .bind(&binding.external_id)
        .bind(&binding.channel_id.0)
        .bind(binding.agent_id.as_ref().map(|id| id.0.clone()))
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }

    /// The binding for one external conversation.
    pub async fn integration_binding(
        &self,
        integration_id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<Option<IntegrationBinding>> {
        let row = sqlx::query_as::<_, BindingRow>(&format!(
            "SELECT {BINDING_COLUMNS} FROM integration_channels
             WHERE integration_id = ? AND external_id = ?"
        ))
        .bind(&integration_id.0)
        .bind(external_id)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        Ok(row.map(BindingRow::into_domain))
    }

    /// Every binding of one connection.
    pub async fn list_integration_bindings(
        &self,
        integration_id: &IntegrationId,
    ) -> CowResult<Vec<IntegrationBinding>> {
        let rows = sqlx::query_as::<_, BindingRow>(&format!(
            "SELECT {BINDING_COLUMNS} FROM integration_channels
             WHERE integration_id = ? ORDER BY external_id"
        ))
        .bind(&integration_id.0)
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        Ok(rows.into_iter().map(BindingRow::into_domain).collect())
    }

    /// The binding of one channel, for the outbound mirror.
    ///
    /// A channel may be bound by several external conversations of one
    /// integration — a Telegram group and its topic, say — so the newest match
    /// is returned and the reply goes to one place.
    pub async fn integration_binding_for_channel(
        &self,
        integration_id: &IntegrationId,
        channel_id: &ChannelId,
    ) -> CowResult<Option<IntegrationBinding>> {
        let row = sqlx::query_as::<_, BindingRow>(&format!(
            "SELECT {BINDING_COLUMNS} FROM integration_channels
             WHERE integration_id = ? AND channel_id = ? ORDER BY external_id LIMIT 1"
        ))
        .bind(&integration_id.0)
        .bind(&channel_id.0)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        Ok(row.map(BindingRow::into_domain))
    }

    /// Which active integration, if any, delivers a channel's messages.
    ///
    /// The reverse of [`Self::integration_binding_for_channel`], and the reason
    /// it exists: a prompt has to say where the reader is, and that is a fact
    /// about the deployment rather than something the prompt may assume. A
    /// channel nobody bound is a CowBot conversation; a bound one is a chat on
    /// a platform whose users never open CowBot at all.
    ///
    /// A revoked integration does not count. Its binding rows are left alone —
    /// revoking says "stop delivering", not "forget where this went" — so a
    /// lookup that ignored `revoked_at` would describe a dead connection.
    pub async fn channel_integration(
        &self,
        channel_id: &ChannelId,
    ) -> CowResult<Option<IntegrationKind>> {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT i.kind FROM integration_channels c
             JOIN integrations i ON i.id = c.integration_id
             WHERE c.channel_id = ? AND i.revoked_at IS NULL
             ORDER BY i.created_at, i.id LIMIT 1",
        )
        .bind(&channel_id.0)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        match row {
            None => Ok(None),
            Some((kind,)) => kind
                .parse::<IntegrationKind>()
                .map(Some)
                .map_err(|_| CowError::Storage(format!("unknown integration kind '{kind}'"))),
        }
    }

    /// Remove one binding.
    pub async fn unbind_integration_channel(
        &self,
        integration_id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<bool> {
        let result = sqlx::query(
            "DELETE FROM integration_channels WHERE integration_id = ? AND external_id = ?",
        )
        .bind(&integration_id.0)
        .bind(external_id)
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(result.rows_affected() > 0)
    }

    /// Every CowBot user allowed to ask through one binding besides the
    /// workspace owner (ADR-0091).
    pub async fn list_integration_askers(
        &self,
        integration_id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<Vec<UserId>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT user_id FROM integration_askers
             WHERE integration_id = ? AND external_id = ? ORDER BY user_id",
        )
        .bind(&integration_id.0)
        .bind(external_id)
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        Ok(ids.into_iter().map(UserId).collect())
    }

    /// Add one user to a binding's asker list. Returns whether it was new.
    pub async fn add_integration_asker(
        &self,
        integration_id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
    ) -> CowResult<bool> {
        let result = sqlx::query(
            "INSERT INTO integration_askers (integration_id, external_id, user_id, added_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(integration_id, external_id, user_id) DO NOTHING",
        )
        .bind(&integration_id.0)
        .bind(external_id)
        .bind(&user_id.0)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(result.rows_affected() > 0)
    }

    /// Replace a binding's asker list with exactly `user_ids`.
    ///
    /// Runs in one transaction so the list a PUT publishes is never half
    /// applied. Returns `(added, removed)` so the caller can audit the change.
    pub async fn replace_integration_askers(
        &self,
        integration_id: &IntegrationId,
        external_id: &str,
        user_ids: &[UserId],
    ) -> CowResult<(Vec<UserId>, Vec<UserId>)> {
        let mut tx = self.pool().begin().await.map_err(db)?;
        let existing: Vec<String> = sqlx::query_scalar(
            "SELECT user_id FROM integration_askers
             WHERE integration_id = ? AND external_id = ? ORDER BY user_id",
        )
        .bind(&integration_id.0)
        .bind(external_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let existing: Vec<UserId> = existing.into_iter().map(UserId).collect();
        let mut desired: Vec<UserId> = Vec::new();
        for id in user_ids {
            if !desired.contains(id) {
                desired.push(id.clone());
            }
        }
        let mut removed = Vec::new();
        for id in &existing {
            if !desired.contains(id) {
                sqlx::query(
                    "DELETE FROM integration_askers
                     WHERE integration_id = ? AND external_id = ? AND user_id = ?",
                )
                .bind(&integration_id.0)
                .bind(external_id)
                .bind(&id.0)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                removed.push(id.clone());
            }
        }
        let now = Utc::now().to_rfc3339();
        let mut added = Vec::new();
        for id in &desired {
            if !existing.contains(id) {
                sqlx::query(
                    "INSERT INTO integration_askers (integration_id, external_id, user_id, added_at)
                     VALUES (?, ?, ?, ?)",
                )
                .bind(&integration_id.0)
                .bind(external_id)
                .bind(&id.0)
                .bind(&now)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                added.push(id.clone());
            }
        }
        tx.commit().await.map_err(db)?;
        Ok((added, removed))
    }

    /// Remove one user from a binding's asker list. Returns whether it existed.
    pub async fn remove_integration_asker(
        &self,
        integration_id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
    ) -> CowResult<bool> {
        let result = sqlx::query(
            "DELETE FROM integration_askers
             WHERE integration_id = ? AND external_id = ? AND user_id = ?",
        )
        .bind(&integration_id.0)
        .bind(external_id)
        .bind(&user_id.0)
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(result.rows_affected() > 0)
    }

    /// Whether `user_id` may ask through one binding: the workspace owner or a
    /// listed asker (ADR-0091).
    pub async fn integration_asker_allowed(
        &self,
        integration_id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
        workspace_id: &WorkspaceId,
    ) -> CowResult<bool> {
        if self.first_owner(workspace_id).await?.as_ref() == Some(user_id) {
            return Ok(true);
        }
        let allowed: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM integration_askers
             WHERE integration_id = ? AND external_id = ? AND user_id = ?",
        )
        .bind(&integration_id.0)
        .bind(external_id)
        .bind(&user_id.0)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        Ok(allowed.is_some())
    }

    /// The connector principal behind a channel message, when its sender is a
    /// bridge account of an active integration bound to the channel (ADR-0091).
    pub async fn channel_connector_principal(
        &self,
        channel_id: &ChannelId,
        user_id: &UserId,
    ) -> CowResult<Option<(IntegrationKind, IntegrationPrincipal)>> {
        #[derive(sqlx::FromRow)]
        struct Row {
            kind: String,
            integration_id: String,
            external_id: String,
            user_id: String,
            display_name: String,
        }
        let row = sqlx::query_as::<_, Row>(
            "SELECT i.kind AS kind, p.integration_id AS integration_id,
                    p.external_id AS external_id, p.user_id AS user_id,
                    p.display_name AS display_name
             FROM integration_channels c
             JOIN integrations i ON i.id = c.integration_id
             JOIN integration_principals p
               ON p.integration_id = c.integration_id AND p.user_id = ?
             WHERE c.channel_id = ? AND i.revoked_at IS NULL
             ORDER BY i.created_at, i.id LIMIT 1",
        )
        .bind(&user_id.0)
        .bind(&channel_id.0)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let kind = row
            .kind
            .parse::<IntegrationKind>()
            .map_err(|_| CowError::Storage(format!("unknown integration kind '{}'", row.kind)))?;
        Ok(Some((
            kind,
            IntegrationPrincipal {
                integration_id: IntegrationId(row.integration_id),
                external_id: row.external_id,
                user_id: UserId(row.user_id),
                display_name: row.display_name,
            },
        )))
    }

    /// Who asked for a channel message through a connector, when it was not the
    /// workspace owner (ADR-0091).
    ///
    /// `None` when the sender is not a bridge account of an active integration
    /// bound to this channel, or is the workspace owner: the owner's own asks
    /// need no attribution line.
    pub async fn connector_attribution(
        &self,
        workspace_id: &WorkspaceId,
        channel_id: &ChannelId,
        user_id: &UserId,
    ) -> CowResult<Option<AskerAttribution>> {
        let Some((platform, principal)) = self
            .channel_connector_principal(channel_id, user_id)
            .await?
        else {
            return Ok(None);
        };
        if self.first_owner(workspace_id).await?.as_ref() == Some(&principal.user_id) {
            return Ok(None);
        }
        Ok(Some(AskerAttribution {
            name: principal.display_name,
            platform,
            user_id: principal.user_id,
        }))
    }

    /// Record the CowBot user a platform account speaks as, replacing a previous
    /// mapping and refreshing the name the platform shows.
    pub async fn save_integration_principal(
        &self,
        principal: &IntegrationPrincipal,
    ) -> CowResult<()> {
        sqlx::query(
            "INSERT INTO integration_principals
                (integration_id, external_id, user_id, display_name)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(integration_id, external_id) DO UPDATE SET
                user_id = excluded.user_id,
                display_name = excluded.display_name",
        )
        .bind(&principal.integration_id.0)
        .bind(&principal.external_id)
        .bind(&principal.user_id.0)
        .bind(&principal.display_name)
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }

    /// The CowBot user for a platform account, if one was mapped.
    pub async fn integration_principal(
        &self,
        integration_id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<Option<IntegrationPrincipal>> {
        let row = sqlx::query_as::<_, PrincipalRow>(&format!(
            "SELECT {PRINCIPAL_COLUMNS} FROM integration_principals
             WHERE integration_id = ? AND external_id = ?"
        ))
        .bind(&integration_id.0)
        .bind(external_id)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        Ok(row.map(PrincipalRow::into_domain))
    }

    /// Every principal of one connection.
    pub async fn list_integration_principals(
        &self,
        integration_id: &IntegrationId,
    ) -> CowResult<Vec<IntegrationPrincipal>> {
        let rows = sqlx::query_as::<_, PrincipalRow>(&format!(
            "SELECT {PRINCIPAL_COLUMNS} FROM integration_principals
             WHERE integration_id = ? ORDER BY display_name"
        ))
        .bind(&integration_id.0)
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        Ok(rows.into_iter().map(PrincipalRow::into_domain).collect())
    }

    /// Claim a platform event id for handling.
    ///
    /// Returns `true` when this call claimed it and `false` when it was already
    /// claimed, so the caller can tell "first delivery" from "a retry" with one
    /// statement and no read-then-write race. The claim must be made *before*
    /// posting the message: a duplicated message in the timeline is worse than a
    /// delivery dropped because the process died between the claim and the post,
    /// since the platform will not retry a delivery it saw acknowledged twice
    /// anyway.
    pub async fn claim_integration_event(
        &self,
        integration_id: &IntegrationId,
        external_event_id: &str,
    ) -> CowResult<bool> {
        let result = sqlx::query(
            "INSERT INTO integration_events (integration_id, external_event_id, received_at)
             VALUES (?, ?, ?)
             ON CONFLICT(integration_id, external_event_id) DO NOTHING",
        )
        .bind(&integration_id.0)
        .bind(external_event_id)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(result.rows_affected() > 0)
    }

    /// Forgo a claimed event id, so a delivery that failed before posting can be
    /// retried by the platform.
    ///
    /// Only the window between the claim and the post should call this; once the
    /// message is stored, the claim must stand or a retry would post twice.
    pub async fn release_integration_event(
        &self,
        integration_id: &IntegrationId,
        external_event_id: &str,
    ) -> CowResult<bool> {
        let result = sqlx::query(
            "DELETE FROM integration_events WHERE integration_id = ? AND external_event_id = ?",
        )
        .bind(&integration_id.0)
        .bind(external_event_id)
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(result.rows_affected() > 0)
    }

    /// Whether a platform event id was already handled.
    pub async fn integration_event_seen(
        &self,
        integration_id: &IntegrationId,
        external_event_id: &str,
    ) -> CowResult<bool> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM integration_events WHERE integration_id = ? AND external_event_id = ?",
        )
        .bind(&integration_id.0)
        .bind(external_event_id)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        Ok(found.is_some())
    }

    /// Drop dedupe rows received before `before`, so the table does not grow for
    /// the life of the deployment.
    pub async fn purge_integration_events(
        &self,
        integration_id: &IntegrationId,
        before: chrono::DateTime<chrono::Utc>,
    ) -> CowResult<u64> {
        let result = sqlx::query(
            "DELETE FROM integration_events WHERE integration_id = ? AND received_at < ?",
        )
        .bind(&integration_id.0)
        .bind(before.to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(result.rows_affected())
    }
}
