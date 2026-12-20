//! Persistence for external bot import bookkeeping (ADR-0094).
//!
//! A row maps one stable source item to the workspace agent, memory entry, or
//! automation it wrote, with fingerprints for update matching. Rows are keyed
//! by workspace, so a server database can hold several workspaces' imports.

use cowbot_core::error::{CowError, CowResult};
use cowbot_core::external_bot::{ExternalBotImportRecord, ExternalBotTargetKind};
use cowbot_core::identity::WorkspaceId;

use crate::error::{db, parse_datetime};
use crate::store::Store;

#[derive(sqlx::FromRow)]
struct ImportRow {
    workspace_id: String,
    source_key: String,
    item_key: String,
    target_kind: String,
    target_id: String,
    source_fingerprint: String,
    imported_fingerprint: String,
    imported_at: String,
}

impl ImportRow {
    fn into_domain(self) -> CowResult<ExternalBotImportRecord> {
        let target_kind = self
            .target_kind
            .parse::<ExternalBotTargetKind>()
            .map_err(|_| {
                CowError::Storage(format!(
                    "unknown external bot target kind '{}'",
                    self.target_kind
                ))
            })?;
        Ok(ExternalBotImportRecord {
            workspace_id: WorkspaceId(self.workspace_id),
            source_key: self.source_key,
            item_key: self.item_key,
            target_kind,
            target_id: self.target_id,
            source_fingerprint: self.source_fingerprint,
            imported_fingerprint: self.imported_fingerprint,
            imported_at: parse_datetime(&self.imported_at)?,
        })
    }
}

const IMPORT_COLUMNS: &str = "workspace_id, source_key, item_key, target_kind, target_id, \
    source_fingerprint, imported_fingerprint, imported_at";

impl Store {
    /// Every bookkeeping row one source folder has in a workspace.
    pub async fn list_external_bot_imports(
        &self,
        workspace_id: &WorkspaceId,
        source_key: &str,
    ) -> CowResult<Vec<ExternalBotImportRecord>> {
        let rows = sqlx::query_as::<_, ImportRow>(&format!(
            "SELECT {IMPORT_COLUMNS} FROM external_bot_imports
             WHERE workspace_id = ? AND source_key = ? ORDER BY item_key"
        ))
        .bind(&workspace_id.0)
        .bind(source_key)
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        rows.into_iter().map(ImportRow::into_domain).collect()
    }

    /// Insert or replace one source item's mapping.
    pub async fn upsert_external_bot_import(
        &self,
        record: &ExternalBotImportRecord,
    ) -> CowResult<()> {
        let imported_at = record.imported_at.to_rfc3339();
        sqlx::query(
            "INSERT INTO external_bot_imports
                (workspace_id, source_key, item_key, target_kind, target_id,
                 source_fingerprint, imported_fingerprint, imported_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (workspace_id, source_key, item_key) DO UPDATE SET
                target_kind = excluded.target_kind,
                target_id = excluded.target_id,
                source_fingerprint = excluded.source_fingerprint,
                imported_fingerprint = excluded.imported_fingerprint,
                imported_at = excluded.imported_at",
        )
        .bind(&record.workspace_id.0)
        .bind(&record.source_key)
        .bind(&record.item_key)
        .bind(record.target_kind.as_str())
        .bind(&record.target_id)
        .bind(&record.source_fingerprint)
        .bind(&record.imported_fingerprint)
        .bind(imported_at)
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn target_kinds_round_trip_their_storage_string() {
        for kind in [
            ExternalBotTargetKind::Agent,
            ExternalBotTargetKind::Memory,
            ExternalBotTargetKind::Automation,
        ] {
            assert_eq!(
                ExternalBotTargetKind::from_str(kind.as_str()).unwrap(),
                kind
            );
        }
        assert!(ExternalBotTargetKind::from_str("unknown").is_err());
    }
}
