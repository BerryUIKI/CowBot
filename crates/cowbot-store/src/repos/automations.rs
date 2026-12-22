//! Persistence for automations and their run history (ADR-0090).

use chrono::{DateTime, Utc};
use cowbot_core::agent::AgentId;
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::automation::{
    Automation, AutomationEventKind, AutomationEventTrigger, AutomationId, AutomationPrecheck,
    AutomationRun, AutomationRunId, AutomationRunOutcome, AutomationRunTrigger, AutomationSchedule,
};
use cowbot_core::channel::ChannelId;
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::WorkspaceId;
use cowbot_core::integration::IntegrationKind;
use cowbot_core::task::TaskId;

use crate::error::{db, parse_datetime, parse_optional_datetime};
use crate::store::Store;

#[derive(sqlx::FromRow)]
struct AutomationRow {
    id: String,
    workspace_id: String,
    name: String,
    prompt: String,
    assignee: String,
    channel_id: Option<String>,
    approval_level: String,
    schedule_expression: Option<String>,
    schedule_timezone: Option<String>,
    event_kind: Option<String>,
    event_platform: Option<String>,
    precheck_command: Option<String>,
    precheck_timeout_seconds: Option<i64>,
    enabled: i64,
    missed_run_grace_minutes: i64,
    created_by: String,
    last_run_at: Option<String>,
    next_run_at: Option<String>,
    created_at: String,
    updated_at: String,
}

impl AutomationRow {
    fn into_domain(self) -> CowResult<Automation> {
        let schedule = match (self.schedule_expression, self.schedule_timezone) {
            (Some(expression), Some(timezone)) => Some(AutomationSchedule {
                expression,
                timezone,
            }),
            (None, None) => None,
            _ => {
                return Err(CowError::Storage(
                    "an automation has half a schedule stored".to_string(),
                ))
            }
        };
        let event = match (self.event_kind, self.event_platform) {
            (Some(kind), platform) => Some(AutomationEventTrigger {
                kind: event_kind_from_str(&kind)?,
                platform: platform
                    .map(|value| {
                        value.parse::<IntegrationKind>().map_err(|_| {
                            CowError::Storage(format!("unknown integration kind '{value}'"))
                        })
                    })
                    .transpose()?,
            }),
            (None, _) => None,
        };
        let precheck = self.precheck_command.map(|command| AutomationPrecheck {
            command,
            timeout_seconds: self
                .precheck_timeout_seconds
                .map(|seconds| seconds.clamp(1, i64::from(u32::MAX)) as u32)
                .unwrap_or(cowbot_core::automation::DEFAULT_PRECHECK_TIMEOUT_SECONDS),
        });
        Ok(Automation {
            id: AutomationId(self.id),
            workspace_id: WorkspaceId(self.workspace_id),
            name: self.name,
            prompt: self.prompt,
            assignee: AgentId(self.assignee),
            channel_id: self.channel_id.map(ChannelId::new),
            approval_level: approval_level_from_str(&self.approval_level)?,
            schedule,
            event,
            precheck,
            enabled: self.enabled != 0,
            missed_run_grace_minutes: self.missed_run_grace_minutes.clamp(0, i64::from(u32::MAX))
                as u32,
            created_by: self.created_by,
            last_run_at: parse_optional_datetime(self.last_run_at.as_deref())?,
            next_run_at: parse_optional_datetime(self.next_run_at.as_deref())?,
            created_at: parse_datetime(&self.created_at)?,
            updated_at: parse_datetime(&self.updated_at)?,
        })
    }
}

#[derive(sqlx::FromRow)]
struct AutomationRunRow {
    id: String,
    automation_id: String,
    trigger: String,
    outcome: String,
    scheduled_for: String,
    task_id: Option<String>,
    detail: Option<String>,
    precheck_exit_code: Option<i64>,
    precheck_output: Option<String>,
    delivery_error: Option<String>,
    started_at: String,
    finished_at: Option<String>,
}

impl AutomationRunRow {
    fn into_domain(self) -> CowResult<AutomationRun> {
        Ok(AutomationRun {
            id: AutomationRunId(self.id),
            automation_id: AutomationId(self.automation_id),
            trigger: run_trigger_from_str(&self.trigger)?,
            outcome: run_outcome_from_str(&self.outcome)?,
            scheduled_for: parse_datetime(&self.scheduled_for)?,
            task_id: self.task_id.map(TaskId),
            detail: self.detail,
            precheck_exit_code: self
                .precheck_exit_code
                .map(|code| code.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
            precheck_output: self.precheck_output,
            delivery_error: self.delivery_error,
            started_at: parse_datetime(&self.started_at)?,
            finished_at: parse_optional_datetime(self.finished_at.as_deref())?,
        })
    }
}

const AUTOMATION_COLUMNS: &str = "id, workspace_id, name, prompt, assignee, channel_id, \
    approval_level, schedule_expression, schedule_timezone, event_kind, event_platform, \
    precheck_command, precheck_timeout_seconds, enabled, missed_run_grace_minutes, created_by, \
    last_run_at, next_run_at, created_at, updated_at";

const RUN_COLUMNS: &str = "id, automation_id, trigger, outcome, scheduled_for, task_id, detail, \
    precheck_exit_code, precheck_output, delivery_error, started_at, finished_at";

fn event_kind_from_str(value: &str) -> CowResult<AutomationEventKind> {
    match value {
        "message" => Ok(AutomationEventKind::Message),
        "mention" => Ok(AutomationEventKind::Mention),
        other => Err(CowError::Storage(format!(
            "unknown automation event kind '{other}'"
        ))),
    }
}

fn run_trigger_from_str(value: &str) -> CowResult<AutomationRunTrigger> {
    match value {
        "scheduled" => Ok(AutomationRunTrigger::Scheduled),
        "event" => Ok(AutomationRunTrigger::Event),
        "manual" => Ok(AutomationRunTrigger::Manual),
        other => Err(CowError::Storage(format!(
            "unknown automation trigger '{other}'"
        ))),
    }
}

fn run_outcome_from_str(value: &str) -> CowResult<AutomationRunOutcome> {
    match value {
        "running" => Ok(AutomationRunOutcome::Running),
        "ran" => Ok(AutomationRunOutcome::Ran),
        "failed" => Ok(AutomationRunOutcome::Failed),
        "skipped_precheck" => Ok(AutomationRunOutcome::SkippedPrecheck),
        "skipped_budget" => Ok(AutomationRunOutcome::SkippedBudget),
        "skipped_missed" => Ok(AutomationRunOutcome::SkippedMissed),
        other => Err(CowError::Storage(format!(
            "unknown automation outcome '{other}'"
        ))),
    }
}

fn approval_level_to_str(level: ApprovalLevel) -> &'static str {
    match level {
        ApprovalLevel::Ask => "ask",
        ApprovalLevel::AcceptEdits => "accept_edits",
        ApprovalLevel::SafeAuto => "safe_auto",
        ApprovalLevel::PlanOnly => "plan_only",
        ApprovalLevel::Trusted => "trusted",
    }
}

fn approval_level_from_str(value: &str) -> CowResult<ApprovalLevel> {
    match value {
        "ask" => Ok(ApprovalLevel::Ask),
        "accept_edits" => Ok(ApprovalLevel::AcceptEdits),
        "safe_auto" => Ok(ApprovalLevel::SafeAuto),
        "plan_only" => Ok(ApprovalLevel::PlanOnly),
        "trusted" => Ok(ApprovalLevel::Trusted),
        other => Err(CowError::Storage(format!(
            "unknown approval level '{other}'"
        ))),
    }
}

impl Store {
    pub async fn create_automation(&self, automation: &Automation) -> CowResult<()> {
        let schedule = automation.schedule.as_ref();
        let event = automation.event.as_ref();
        let precheck = automation.precheck.as_ref();
        sqlx::query(
            "INSERT INTO automations
                (id, workspace_id, name, prompt, assignee, channel_id, approval_level,
                 schedule_expression, schedule_timezone, event_kind, event_platform,
                 precheck_command, precheck_timeout_seconds, enabled, missed_run_grace_minutes,
                 created_by, last_run_at, next_run_at, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&automation.id.0)
        .bind(&automation.workspace_id.0)
        .bind(&automation.name)
        .bind(&automation.prompt)
        .bind(&automation.assignee.0)
        .bind(automation.channel_id.as_ref().map(|id| &id.0))
        .bind(approval_level_to_str(automation.approval_level))
        .bind(schedule.map(|s| s.expression.as_str()))
        .bind(schedule.map(|s| s.timezone.as_str()))
        .bind(event.map(|e| e.kind.as_str()))
        .bind(event.and_then(|e| e.platform.map(IntegrationKind::as_str)))
        .bind(precheck.map(|p| p.command.as_str()))
        .bind(precheck.map(|p| i64::from(p.timeout_seconds)))
        .bind(i64::from(automation.enabled))
        .bind(i64::from(automation.missed_run_grace_minutes))
        .bind(&automation.created_by)
        .bind(automation.last_run_at.map(|at| at.to_rfc3339()))
        .bind(automation.next_run_at.map(|at| at.to_rfc3339()))
        .bind(automation.created_at.to_rfc3339())
        .bind(automation.updated_at.to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }

    pub async fn get_automation(&self, id: &AutomationId) -> CowResult<Option<Automation>> {
        let row = sqlx::query_as::<_, AutomationRow>(&format!(
            "SELECT {AUTOMATION_COLUMNS} FROM automations WHERE id = ?"
        ))
        .bind(&id.0)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        row.map(AutomationRow::into_domain).transpose()
    }

    pub async fn list_automations(&self, workspace_id: &WorkspaceId) -> CowResult<Vec<Automation>> {
        let rows = sqlx::query_as::<_, AutomationRow>(&format!(
            "SELECT {AUTOMATION_COLUMNS} FROM automations
             WHERE workspace_id = ? ORDER BY name COLLATE NOCASE, id"
        ))
        .bind(&workspace_id.0)
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        rows.into_iter().map(AutomationRow::into_domain).collect()
    }

    /// Enabled automations whose next occurrence is at or before `now`, across
    /// every workspace.
    pub async fn list_due_automations(&self, now: DateTime<Utc>) -> CowResult<Vec<Automation>> {
        let rows = sqlx::query_as::<_, AutomationRow>(&format!(
            "SELECT {AUTOMATION_COLUMNS} FROM automations
             WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?
             ORDER BY next_run_at, id"
        ))
        .bind(now.to_rfc3339())
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        rows.into_iter().map(AutomationRow::into_domain).collect()
    }

    /// Advance only the occurrence we read. A competing tick, edit, pause or
    /// deletion invalidates this claim and must not dispatch stale work.
    pub async fn advance_automation(
        &self,
        current: &Automation,
        next: Option<DateTime<Utc>>,
        started: Option<DateTime<Utc>>,
    ) -> CowResult<bool> {
        let revision = Utc::now().max(current.updated_at + chrono::Duration::microseconds(1));
        let result = sqlx::query(
            "UPDATE automations SET next_run_at = ?, last_run_at = COALESCE(?, last_run_at), updated_at = ?
             WHERE id = ? AND enabled = 1 AND next_run_at = ? AND updated_at = ?"
        )
        .bind(next.map(|at| at.to_rfc3339()))
        .bind(started.map(|at| at.to_rfc3339()))
        .bind(revision.to_rfc3339())
        .bind(&current.id.0)
        .bind(current.next_run_at.map(|at| at.to_rfc3339()))
        .bind(current.updated_at.to_rfc3339())
        .execute(self.pool()).await.map_err(db)?;
        Ok(result.rows_affected() == 1)
    }

    /// Reject stale settings writes too, so an edit cannot undo a tick.
    pub async fn update_automation(
        &self,
        automation: &Automation,
        expected_revision: DateTime<Utc>,
    ) -> CowResult<()> {
        let schedule = automation.schedule.as_ref();
        let event = automation.event.as_ref();
        let precheck = automation.precheck.as_ref();
        let result = sqlx::query(
            "UPDATE automations SET
                name = ?, prompt = ?, assignee = ?, channel_id = ?, approval_level = ?,
                schedule_expression = ?, schedule_timezone = ?, event_kind = ?, event_platform = ?,
                precheck_command = ?, precheck_timeout_seconds = ?, enabled = ?,
                missed_run_grace_minutes = ?, last_run_at = ?, next_run_at = ?, updated_at = ?
             WHERE id = ? AND updated_at = ?",
        )
        .bind(&automation.name)
        .bind(&automation.prompt)
        .bind(&automation.assignee.0)
        .bind(automation.channel_id.as_ref().map(|id| &id.0))
        .bind(approval_level_to_str(automation.approval_level))
        .bind(schedule.map(|s| s.expression.as_str()))
        .bind(schedule.map(|s| s.timezone.as_str()))
        .bind(event.map(|e| e.kind.as_str()))
        .bind(event.and_then(|e| e.platform.map(IntegrationKind::as_str)))
        .bind(precheck.map(|p| p.command.as_str()))
        .bind(precheck.map(|p| i64::from(p.timeout_seconds)))
        .bind(i64::from(automation.enabled))
        .bind(i64::from(automation.missed_run_grace_minutes))
        .bind(automation.last_run_at.map(|at| at.to_rfc3339()))
        .bind(automation.next_run_at.map(|at| at.to_rfc3339()))
        .bind(automation.updated_at.to_rfc3339())
        .bind(&automation.id.0)
        .bind(expected_revision.to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        if result.rows_affected() != 1 {
            return Err(CowError::Storage(
                "Automation changed. Refresh and try again.".into(),
            ));
        }
        Ok(())
    }

    /// Delete an automation and, by cascade, its run history.
    pub async fn delete_automation(&self, id: &AutomationId) -> CowResult<bool> {
        let affected = sqlx::query("DELETE FROM automations WHERE id = ?")
            .bind(&id.0)
            .execute(self.pool())
            .await
            .map_err(db)?
            .rows_affected();
        Ok(affected > 0)
    }

    /// Mark runs left `running` by a previous process as failed.
    ///
    /// Called at startup: only the process that owns the database may call it
    /// before its first automation tick. A server deploy shares one database
    /// with no other server, and the desktop calls it before opening a profile
    /// (issue #370, #374).
    pub async fn finish_interrupted_automation_runs(&self) -> CowResult<u64> {
        let result = sqlx::query(
            "UPDATE automation_runs SET outcome = 'failed', finished_at = ?,
             detail = 'CowBot stopped before the automation finished.' WHERE outcome = 'running'",
        )
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(result.rows_affected())
    }

    pub async fn create_automation_run(&self, run: &AutomationRun) -> CowResult<()> {
        sqlx::query(
            "INSERT INTO automation_runs
                (id, automation_id, trigger, outcome, scheduled_for, task_id, detail,
                 precheck_exit_code, precheck_output, delivery_error, started_at, finished_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&run.id.0)
        .bind(&run.automation_id.0)
        .bind(run.trigger.as_str())
        .bind(run.outcome.as_str())
        .bind(run.scheduled_for.to_rfc3339())
        .bind(run.task_id.as_ref().map(|id| &id.0))
        .bind(&run.detail)
        .bind(run.precheck_exit_code.map(i64::from))
        .bind(&run.precheck_output)
        .bind(&run.delivery_error)
        .bind(run.started_at.to_rfc3339())
        .bind(run.finished_at.map(|at| at.to_rfc3339()))
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }

    pub async fn update_automation_run(&self, run: &AutomationRun) -> CowResult<()> {
        sqlx::query(
            "UPDATE automation_runs SET
                outcome = ?, task_id = ?, detail = ?, precheck_exit_code = ?,
                precheck_output = ?, delivery_error = ?, finished_at = ?
             WHERE id = ?",
        )
        .bind(run.outcome.as_str())
        .bind(run.task_id.as_ref().map(|id| &id.0))
        .bind(&run.detail)
        .bind(run.precheck_exit_code.map(i64::from))
        .bind(&run.precheck_output)
        .bind(&run.delivery_error)
        .bind(run.finished_at.map(|at| at.to_rfc3339()))
        .bind(&run.id.0)
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }

    pub async fn get_automation_run(
        &self,
        id: &AutomationRunId,
    ) -> CowResult<Option<AutomationRun>> {
        let row = sqlx::query_as::<_, AutomationRunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM automation_runs WHERE id = ?"
        ))
        .bind(&id.0)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        row.map(AutomationRunRow::into_domain).transpose()
    }

    /// Newest runs of one automation first.
    pub async fn list_automation_runs(
        &self,
        automation_id: &AutomationId,
        limit: u32,
    ) -> CowResult<Vec<AutomationRun>> {
        let rows = sqlx::query_as::<_, AutomationRunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM automation_runs
             WHERE automation_id = ? ORDER BY scheduled_for DESC, started_at DESC, id DESC
             LIMIT ?"
        ))
        .bind(&automation_id.0)
        .bind(i64::from(limit.clamp(1, 500)))
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        rows.into_iter()
            .map(AutomationRunRow::into_domain)
            .collect()
    }

    /// The newest run of an automation, if it has run.
    pub async fn latest_automation_run(
        &self,
        automation_id: &AutomationId,
    ) -> CowResult<Option<AutomationRun>> {
        Ok(self
            .list_automation_runs(automation_id, 1)
            .await?
            .into_iter()
            .next())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    async fn store_with_workspace() -> (Store, WorkspaceId) {
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let workspace = cowbot_core::identity::Workspace::new("Team");
        store.create_workspace(&workspace).await.unwrap();
        (store, workspace.id)
    }

    fn sample(workspace_id: &WorkspaceId) -> Automation {
        let now = Utc.with_ymd_and_hms(2026, 12, 16, 8, 0, 0).unwrap();
        Automation {
            id: AutomationId::random(),
            workspace_id: workspace_id.clone(),
            name: "Nightly triage".into(),
            prompt: "Triage the inbox".into(),
            assignee: AgentId::new("agent-1"),
            channel_id: None,
            approval_level: ApprovalLevel::SafeAuto,
            schedule: Some(AutomationSchedule {
                expression: "FREQ=DAILY;BYHOUR=9;BYMINUTE=0".into(),
                timezone: "Europe/Stockholm".into(),
            }),
            event: Some(
                AutomationEventTrigger::new(AutomationEventKind::Mention)
                    .on_platform(IntegrationKind::Slack),
            ),
            precheck: Some(AutomationPrecheck::new("test -f ready").with_timeout(15)),
            enabled: true,
            missed_run_grace_minutes: 45,
            created_by: "user-1".into(),
            last_run_at: Some(now),
            next_run_at: Some(now + chrono::Duration::hours(1)),
            created_at: now,
            updated_at: now,
        }
    }

    #[tokio::test]
    async fn an_automation_round_trips_every_field() {
        let (store, workspace_id) = store_with_workspace().await;
        let mut automation = sample(&workspace_id);
        // A channel foreign key needs the channel to exist.
        store
            .create_channel(
                &workspace_id,
                &cowbot_core::channel::Channel::new("news", ""),
            )
            .await
            .unwrap();
        let channel_id = store.list_channels(&workspace_id).await.unwrap()[0]
            .id
            .clone();
        automation.channel_id = Some(channel_id);

        store.create_automation(&automation).await.unwrap();
        let loaded = store.get_automation(&automation.id).await.unwrap().unwrap();
        assert_eq!(loaded, automation);

        let listed = store.list_automations(&workspace_id).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, automation.id);
    }

    #[tokio::test]
    async fn due_automations_are_enabled_and_past_their_next_run() {
        let (store, workspace_id) = store_with_workspace().await;
        let due_time = Utc.with_ymd_and_hms(2026, 12, 16, 9, 0, 0).unwrap();
        let mut due = sample(&workspace_id);
        due.next_run_at = Some(due_time - chrono::Duration::minutes(1));
        let mut later = sample(&workspace_id);
        later.next_run_at = Some(due_time + chrono::Duration::minutes(1));
        let mut paused = sample(&workspace_id);
        paused.enabled = false;
        paused.next_run_at = Some(due_time - chrono::Duration::minutes(1));
        let mut event_only = sample(&workspace_id);
        event_only.schedule = None;
        event_only.next_run_at = None;
        for automation in [&due, &later, &paused, &event_only] {
            store.create_automation(automation).await.unwrap();
        }

        let found = store.list_due_automations(due_time).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, due.id);
    }

    #[tokio::test]
    async fn runs_are_listed_newest_first_and_cascade_with_their_automation() {
        let (store, workspace_id) = store_with_workspace().await;
        let automation = sample(&workspace_id);
        store.create_automation(&automation).await.unwrap();

        let first = AutomationRun::new(
            automation.id.clone(),
            AutomationRunTrigger::Scheduled,
            Utc.with_ymd_and_hms(2026, 12, 16, 8, 0, 0).unwrap(),
        );
        let second = AutomationRun::new(
            automation.id.clone(),
            AutomationRunTrigger::Manual,
            Utc.with_ymd_and_hms(2026, 12, 16, 10, 0, 0).unwrap(),
        );
        store.create_automation_run(&first).await.unwrap();
        store.create_automation_run(&second).await.unwrap();

        let mut finished = first.clone();
        finished.outcome = AutomationRunOutcome::SkippedPrecheck;
        finished.detail = Some("exit code 1".into());
        finished.precheck_exit_code = Some(1);
        finished.precheck_output = Some("not ready".into());
        finished.finished_at = Some(Utc::now());
        store.update_automation_run(&finished).await.unwrap();
        let loaded = store.get_automation_run(&first.id).await.unwrap().unwrap();
        assert_eq!(loaded, finished);

        let runs = store
            .list_automation_runs(&automation.id, 10)
            .await
            .unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].id, second.id);
        assert_eq!(
            store
                .latest_automation_run(&automation.id)
                .await
                .unwrap()
                .unwrap()
                .id,
            second.id
        );

        assert_eq!(store.finish_interrupted_automation_runs().await.unwrap(), 1);
        let recovered = store.get_automation_run(&second.id).await.unwrap().unwrap();
        assert_eq!(recovered.outcome, AutomationRunOutcome::Failed);
        assert!(recovered.finished_at.is_some());
        assert_eq!(
            store.get_automation_run(&first.id).await.unwrap().unwrap(),
            finished
        );
        assert_eq!(store.finish_interrupted_automation_runs().await.unwrap(), 0);

        assert!(store.delete_automation(&automation.id).await.unwrap());
        assert!(store
            .list_automation_runs(&automation.id, 10)
            .await
            .unwrap()
            .is_empty());
    }
}
