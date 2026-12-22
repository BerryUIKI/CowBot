//! Automations: scheduled and connector-event work on the assignment tree
//! (ADR-0090).
//!
//! [`AutomationService`] owns validation and storage of automation records and
//! their run history. [`AutomationEngine`] is the runtime half: it finds due
//! automations, applies the missed-run grace and precheck, asks an
//! [`AutomationHost`] to run the task through the assignment runtime, and
//! writes one run row per attempt.
//!
//! The host is the seam between this crate and the runtime that owns a model
//! provider: the server's `TurnExecutor` and the desktop's `LocalClient` each
//! implement it, so budgets, approvals, and tool gating stay exactly what a
//! normal task run gets.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cowbot_bus::EventBus;
use cowbot_core::agent::AgentId;
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::assignment::{AssignmentOrigin, AssignmentRequester};
use cowbot_core::automation::{
    Automation, AutomationEventTrigger, AutomationId, AutomationPrecheck, AutomationRun,
    AutomationRunId, AutomationRunOutcome, AutomationRunTrigger, AutomationUpdate, NewAutomation,
    ParsedSchedule,
};
use cowbot_core::channel::{ChannelId, Sender};
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::{UserId, WorkspaceId};
use cowbot_core::integration::IntegrationKind;
use cowbot_core::task::{AskerAttribution, Task, TaskId, TaskSource};
use cowbot_store::Store;
use tracing::{info, warn};

use crate::channels::ChannelService;
use crate::credit::Reservation;

/// Maximum characters of precheck output kept with a run row.
pub const MAX_PRECHECK_OUTPUT_CHARS: usize = 2_000;

/// A stored inbound connector message that event automations can match.
#[derive(Debug, Clone)]
pub struct ConnectorEvent {
    pub platform: IntegrationKind,
    pub channel_id: ChannelId,
    /// The platform's id for the delivery, for the run's detail.
    pub event_id: String,
    pub author_name: String,
    pub text: String,
    pub addresses_bot: bool,
    pub occurred_at: DateTime<Utc>,
    /// Who asked through the connector, when it was not the workspace owner
    /// (ADR-0091). Copied onto the task the event starts.
    pub asked_by: Option<AskerAttribution>,
}

/// The hook the inbound pipeline calls after storing a connector message.
pub trait ConnectorEvents: Send + Sync {
    fn message_stored(&self, workspace_id: WorkspaceId, event: ConnectorEvent);
}

/// The runtime an automation run executes in.
///
/// Implementations own the provider, tools, and credit policy, so the engine
/// never touches them; it only asks for a task to be run and for its budget to
/// be held and settled.
#[async_trait]
pub trait AutomationHost: Send + Sync {
    /// Run `task` through the assignment runtime and return its output.
    async fn execute_task(
        &self,
        workspace_id: &WorkspaceId,
        task: &Task,
        approval_level: ApprovalLevel,
        requester: AssignmentRequester,
    ) -> CowResult<String>;

    /// Working directory for a precheck shell command.
    fn precheck_dir(&self, _workspace_id: &WorkspaceId) -> Option<PathBuf> {
        None
    }

    /// Hold the worst-case cost of one run, or `None` when the requester
    /// cannot pay. The default is a free policy: nothing is held.
    async fn reserve(
        &self,
        _workspace_id: &WorkspaceId,
        _requester: &UserId,
    ) -> CowResult<Option<Reservation>> {
        Ok(Some(Reservation::none()))
    }

    /// Settle or release a hold after the run (`succeeded` is false for a run
    /// that did not complete). The default releases nothing.
    async fn settle(
        &self,
        _workspace_id: &WorkspaceId,
        _requester: &UserId,
        _reservation: Reservation,
        _task_id: &TaskId,
        _succeeded: bool,
    ) -> CowResult<()> {
        Ok(())
    }
}

/// A host with no runtime behind it, for reading records or testing CRUD.
pub struct NoAutomationHost;

#[async_trait]
impl AutomationHost for NoAutomationHost {
    async fn execute_task(
        &self,
        _workspace_id: &WorkspaceId,
        _task: &Task,
        _approval_level: ApprovalLevel,
        _requester: AssignmentRequester,
    ) -> CowResult<String> {
        Err(CowError::Config(
            "this runtime cannot execute automations; no model provider is configured".into(),
        ))
    }
}

/// Validation and storage of automation records (ADR-0090).
#[derive(Clone)]
pub struct AutomationService {
    store: Store,
    bus: EventBus,
}

impl AutomationService {
    pub fn new(store: Store, bus: EventBus) -> Self {
        Self { store, bus }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn bus(&self) -> &EventBus {
        &self.bus
    }

    /// Validate and store a new automation, computing its first occurrence.
    pub async fn create(
        &self,
        workspace_id: &WorkspaceId,
        new: NewAutomation,
        created_by: impl Into<String>,
    ) -> CowResult<Automation> {
        let new = new.validate()?;
        self.check_assignee(workspace_id, &new.assignee).await?;
        self.check_channel(workspace_id, new.channel_id.as_ref())
            .await?;
        let now = Utc::now();
        let next_run_at = match &new.schedule {
            Some(schedule) => next_occurrence(schedule, now)?,
            None => None,
        };
        let automation = Automation {
            id: AutomationId::random(),
            workspace_id: workspace_id.clone(),
            name: new.name,
            prompt: new.prompt,
            assignee: new.assignee,
            channel_id: new.channel_id,
            approval_level: new.approval_level,
            schedule: new.schedule,
            event: new.event,
            precheck: new.precheck,
            enabled: new.enabled,
            missed_run_grace_minutes: new.missed_run_grace_minutes,
            created_by: created_by.into(),
            last_run_at: None,
            next_run_at,
            created_at: now,
            updated_at: now,
        };
        self.store.create_automation(&automation).await?;
        Ok(automation)
    }

    pub async fn list(&self, workspace_id: &WorkspaceId) -> CowResult<Vec<Automation>> {
        self.store.list_automations(workspace_id).await
    }

    pub async fn get(&self, id: &AutomationId) -> CowResult<Option<Automation>> {
        self.store.get_automation(id).await
    }

    /// Apply a partial update and recompute the next occurrence when needed.
    pub async fn update(
        &self,
        id: &AutomationId,
        update: &AutomationUpdate,
    ) -> CowResult<Automation> {
        let current = self
            .store
            .get_automation(id)
            .await?
            .ok_or_else(|| CowError::NotFound(format!("automation '{id}' was not found")))?;
        let mut next = update.apply(&current)?;
        self.check_assignee(&next.workspace_id, &next.assignee)
            .await?;
        self.check_channel(&next.workspace_id, next.channel_id.as_ref())
            .await?;
        let now = Utc::now();
        let schedule_changed = update.changes_schedule();
        let reenabled = !current.enabled && next.enabled;
        if let Some(schedule) = &next.schedule {
            if schedule_changed
                || next.next_run_at.is_none()
                || (reenabled && next.next_run_at.is_some_and(|at| at <= now))
            {
                next.next_run_at = next_occurrence(schedule, now)?;
            }
        } else {
            next.next_run_at = None;
        }
        next.updated_at = next
            .updated_at
            .max(current.updated_at + chrono::Duration::microseconds(1));
        self.store
            .update_automation(&next, current.updated_at)
            .await?;
        Ok(next)
    }

    /// Enable or pause an automation.
    pub async fn set_enabled(&self, id: &AutomationId, enabled: bool) -> CowResult<Automation> {
        self.update(
            id,
            &AutomationUpdate {
                enabled: Some(enabled),
                ..AutomationUpdate::default()
            },
        )
        .await
    }

    /// Delete an automation and its run history.
    pub async fn delete(&self, id: &AutomationId) -> CowResult<()> {
        if !self.store.delete_automation(id).await? {
            return Err(CowError::NotFound(format!(
                "automation '{id}' was not found"
            )));
        }
        Ok(())
    }

    /// Newest runs first.
    pub async fn runs(&self, id: &AutomationId, limit: u32) -> CowResult<Vec<AutomationRun>> {
        self.store.list_automation_runs(id, limit).await
    }

    /// Retry posting a run's output to its channel without re-running the
    /// agent (issue #375).
    ///
    /// Only a finished run that executed successfully, has a task, and is
    /// still marked with a failed delivery can be retried. The second post
    /// fails silently: the message is persisted before any delivery failure
    /// can be reported, so a repeated click never posts it twice.
    pub async fn retry_delivery(
        &self,
        automation_id: &AutomationId,
        run_id: &AutomationRunId,
    ) -> CowResult<AutomationRun> {
        let automation = self
            .store
            .get_automation(automation_id)
            .await?
            .ok_or_else(|| {
                CowError::NotFound(format!("automation '{automation_id}' was not found"))
            })?;
        let mut run = self
            .store
            .get_automation_run(run_id)
            .await?
            .filter(|run| &run.automation_id == automation_id)
            .ok_or_else(|| {
                CowError::NotFound(format!("automation run '{run_id}' was not found"))
            })?;
        let channel_id = automation.channel_id.clone().ok_or_else(|| {
            CowError::Config("this automation has no channel to deliver to".into())
        })?;
        if run.outcome != AutomationRunOutcome::Ran || run.delivery_error.is_none() {
            return Err(CowError::Config(
                "only a run whose channel delivery failed can be retried".into(),
            ));
        }
        let task_id = run.task_id.clone().ok_or_else(|| {
            CowError::Storage("the failed delivery has no task output to post".into())
        })?;
        let task = self
            .store
            .get_task(&task_id)
            .await?
            .ok_or_else(|| CowError::Storage(format!("task '{task_id}' was not found")))?;
        let output = match task.status {
            cowbot_core::task::TaskStatus::Completed { output } => output,
            _ => {
                return Err(CowError::Config(
                    "the task has no completed output to re-post".into(),
                ))
            }
        };
        let channels = ChannelService::new(self.store.clone(), self.bus.clone());
        match channels
            .post_message(
                &channel_id,
                Sender::Agent(automation.assignee.clone()),
                output,
            )
            .await
        {
            Ok(message) => {
                run.delivery_error = None;
                run.detail = Some(format!("delivered to channel as message {}", message.id));
                self.store.update_automation_run(&run).await?;
                Ok(run)
            }
            Err(error) => {
                run.delivery_error = Some(error.to_string());
                self.store.update_automation_run(&run).await?;
                Err(error)
            }
        }
    }

    /// Run one precheck now and return its result without touching a schedule
    /// or run history (issue #367).
    pub async fn test_precheck(
        &self,
        precheck: &AutomationPrecheck,
        dir: Option<&std::path::Path>,
    ) -> PrecheckResult {
        run_precheck(precheck, dir).await
    }

    async fn check_assignee(
        &self,
        workspace_id: &WorkspaceId,
        assignee: &AgentId,
    ) -> CowResult<()> {
        if !self
            .store
            .agent_in_workspace(assignee, workspace_id)
            .await?
        {
            return Err(CowError::NotFound(format!(
                "agent '{}' was not found in this workspace",
                assignee
            )));
        }
        Ok(())
    }

    async fn check_channel(
        &self,
        workspace_id: &WorkspaceId,
        channel_id: Option<&ChannelId>,
    ) -> CowResult<()> {
        let Some(channel_id) = channel_id else {
            return Ok(());
        };
        if !self
            .store
            .channel_in_workspace(channel_id, workspace_id)
            .await?
        {
            return Err(CowError::NotFound(format!(
                "channel '{}' was not found in this workspace",
                channel_id
            )));
        }
        if let Some(channel) = self.store.get_channel(channel_id).await? {
            if channel.is_conversation() {
                return Err(CowError::Config(
                    "an automation's channel must be a group channel or a direct conversation, not a user-created conversation"
                        .into(),
                ));
            }
        }
        Ok(())
    }
}

/// The next occurrence strictly after `after` for a stored schedule.
pub fn next_occurrence(
    schedule: &cowbot_core::automation::AutomationSchedule,
    after: DateTime<Utc>,
) -> CowResult<Option<DateTime<Utc>>> {
    let parsed = ParsedSchedule::parse(&schedule.expression, &schedule.timezone)?;
    Ok(parsed.next_after(after))
}

/// The scheduler's view of automations: due ticks, connector events, and
/// manual runs (ADR-0090).
#[derive(Clone)]
pub struct AutomationEngine {
    store: Store,
    bus: EventBus,
    host: Arc<dyn AutomationHost>,
    state: AutomationRunState,
}

/// The in-flight and claim state an engine shares across its clones.
///
/// A client that builds an engine per tick passes the same state every time,
/// so a run still in flight and a claim held by the previous tick are seen by
/// the next one (ADR-0090).
#[derive(Clone, Default)]
pub struct AutomationRunState {
    /// All active attempts including manual and event runs.
    active: Arc<AtomicUsize>,
    /// Only scheduled runs suppress overlapping occurrences.
    running: Arc<Mutex<HashSet<AutomationId>>>,
    claim: Arc<tokio::sync::Mutex<()>>,
}

impl AutomationRunState {
    /// Hold the profile open while the host hands work to the engine.
    pub fn begin_dispatch(&self) -> impl Drop {
        self.activity()
    }

    fn activity(&self) -> Activity {
        self.active.fetch_add(1, Ordering::SeqCst);
        Activity(self.active.clone())
    }

    pub fn work_in_flight(&self) -> bool {
        self.active.load(Ordering::SeqCst) != 0
    }
}

struct Activity(Arc<AtomicUsize>);
impl Drop for Activity {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Claim {
    automation: Automation,
    running: Arc<Mutex<HashSet<AutomationId>>>,
    _activity: Activity,
}
impl Drop for Claim {
    fn drop(&mut self) {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.automation.id);
    }
}

impl AutomationEngine {
    pub fn new(store: Store, bus: EventBus, host: Arc<dyn AutomationHost>) -> Self {
        Self::with_state(store, bus, host, AutomationRunState::default())
    }

    pub fn with_state(
        store: Store,
        bus: EventBus,
        host: Arc<dyn AutomationHost>,
        state: AutomationRunState,
    ) -> Self {
        Self {
            store,
            bus,
            host,
            state,
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn bus(&self) -> &EventBus {
        &self.bus
    }

    pub fn services(&self) -> AutomationService {
        AutomationService::new(self.store.clone(), self.bus.clone())
    }

    /// Claim every automation due at `now`, run them concurrently, and wait
    /// for them to finish. Returns how many runs were started.
    pub async fn tick(&self, now: DateTime<Utc>) -> CowResult<usize> {
        let claimed = self.claim_due(now).await?;
        let count = claimed.len();
        let mut handles = Vec::with_capacity(count);
        for claim in claimed {
            let engine = self.clone();
            handles.push(tokio::spawn(async move { engine.run_claimed(claim).await }));
        }
        for handle in handles {
            match handle.await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => warn!(%error, "an automation run could not be recorded"),
                Err(error) => warn!(%error, "an automation run task failed"),
            }
        }
        Ok(count)
    }

    /// Claim due automations and start their runs without waiting.
    ///
    /// The ticker a host runs uses this so a long run never delays the next
    /// tick: the claim phase advances `next_run_at` before any run starts, so
    /// the next tick sees only occurrences that are actually due. Returns how
    /// many runs were started.
    pub async fn tick_detached(&self, now: DateTime<Utc>) -> CowResult<usize> {
        let claimed = self.claim_due(now).await?;
        let count = claimed.len();
        for claim in claimed {
            let engine = self.clone();
            tokio::spawn(async move {
                if let Err(error) = engine.run_claimed(claim).await {
                    warn!(%error, "an automation run could not be recorded");
                }
            });
        }
        Ok(count)
    }

    /// Isolate storage errors per occurrence. Each successful claim owns its
    /// in-flight mark until completion, cancellation or unwind.
    async fn claim_due(&self, now: DateTime<Utc>) -> CowResult<Vec<Claim>> {
        let _guard = self.state.claim.lock().await;
        let mut claimed = Vec::new();
        for automation in self.store.list_due_automations(now).await? {
            let id = automation.id.clone();
            match self.claim_one(automation, now).await {
                Ok(Some(claim)) => claimed.push(claim),
                Ok(None) => {}
                Err(error) => warn!(automation = %id, %error, "could not claim automation"),
            }
        }
        Ok(claimed)
    }

    async fn claim_one(
        &self,
        automation: Automation,
        now: DateTime<Utc>,
    ) -> CowResult<Option<Claim>> {
        let Some(due) = automation.next_run_at else {
            return Ok(None);
        };
        let next = match &automation.schedule {
            Some(schedule) => next_occurrence(schedule, now)?,
            None => None,
        };
        let skip = if now - due > automation.grace() {
            Some((
                AutomationRunOutcome::SkippedMissed,
                "the occurrence was past its missed-run grace window",
            ))
        } else if self
            .state
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&automation.id)
        {
            Some((
                AutomationRunOutcome::Failed,
                "the previous run had not finished when this occurrence was due",
            ))
        } else {
            None
        };
        let activity = self.state.activity();
        if !self
            .store
            .advance_automation(&automation, next, skip.is_none().then_some(now))
            .await?
        {
            return Ok(None);
        }
        if let Some((outcome, detail)) = skip {
            self.record_skip(
                &automation,
                AutomationRunTrigger::Scheduled,
                due,
                outcome,
                Some(detail.into()),
            )
            .await?;
            return Ok(None);
        }
        self.state
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(automation.id.clone());
        Ok(Some(Claim {
            automation,
            running: self.state.running.clone(),
            _activity: activity,
        }))
    }

    async fn run_claimed(&self, claim: Claim) -> CowResult<AutomationRun> {
        let due = claim.automation.next_run_at.expect("claimed occurrence");
        self.run_automation(
            &claim.automation,
            AutomationRunTrigger::Scheduled,
            due,
            None,
            None,
        )
        .await
    }

    /// Start every enabled event automation that matches `event`.
    pub async fn dispatch_event(
        &self,
        workspace_id: &WorkspaceId,
        event: ConnectorEvent,
    ) -> CowResult<Vec<AutomationRun>> {
        let automations = self.store.list_automations(workspace_id).await?;
        let _activity = self.state.activity();
        let mut runs = Vec::new();
        for automation in automations {
            if !automation.enabled {
                continue;
            }
            let Some(trigger) = &automation.event else {
                continue;
            };
            if !event_matches(trigger, &event) {
                continue;
            }
            let context = format!(
                "Connector event on {}: {} wrote: {}",
                event.platform.display_name(),
                event.author_name.trim(),
                event.text.trim()
            );
            runs.push(
                self.run_automation(
                    &automation,
                    AutomationRunTrigger::Event,
                    event.occurred_at,
                    Some(context),
                    event.asked_by.clone(),
                )
                .await?,
            );
        }
        Ok(runs)
    }

    /// Run an automation once on demand. The precheck is bypassed, matching a
    /// person testing the automation before waiting for its schedule.
    pub async fn run_now(&self, id: &AutomationId) -> CowResult<AutomationRun> {
        let automation = self
            .store
            .get_automation(id)
            .await?
            .ok_or_else(|| CowError::NotFound(format!("automation '{id}' was not found")))?;
        let _activity = self.state.activity();
        self.run_automation(
            &automation,
            AutomationRunTrigger::Manual,
            Utc::now(),
            None,
            None,
        )
        .await
    }

    /// Start a manual run without waiting for it to finish.
    ///
    /// Records the row in `running` first and returns that row, so a surface
    /// can show the run at once and pick up the outcome when the row changes.
    pub async fn run_now_detached(&self, id: &AutomationId) -> CowResult<AutomationRun> {
        let automation = self
            .store
            .get_automation(id)
            .await?
            .ok_or_else(|| CowError::NotFound(format!("automation '{id}' was not found")))?;
        let activity = self.state.activity();
        let run = AutomationRun::new(
            automation.id.clone(),
            AutomationRunTrigger::Manual,
            Utc::now(),
        );
        self.store.create_automation_run(&run).await?;
        let engine = self.clone();
        let run_id = run.id.clone();
        tokio::spawn(async move {
            let _activity = activity;
            if let Err(error) = engine
                .continue_recorded_run(
                    &automation,
                    AutomationRunTrigger::Manual,
                    None,
                    None,
                    run_id,
                )
                .await
            {
                warn!(%error, "a manual automation run could not be recorded");
            }
        });
        Ok(run)
    }

    /// Record a skipped attempt that never reached the host.
    async fn record_skip(
        &self,
        automation: &Automation,
        trigger: AutomationRunTrigger,
        scheduled_for: DateTime<Utc>,
        outcome: AutomationRunOutcome,
        detail: Option<String>,
    ) -> CowResult<AutomationRun> {
        let mut run = AutomationRun::new(automation.id.clone(), trigger, scheduled_for);
        run.outcome = outcome;
        run.detail = detail;
        run.finished_at = Some(Utc::now());
        self.store.create_automation_run(&run).await?;
        Ok(run)
    }

    /// Execute one attempt: precheck, budget hold, task, assignment, and the
    /// run row that records how it ended.
    async fn run_automation(
        &self,
        automation: &Automation,
        trigger: AutomationRunTrigger,
        scheduled_for: DateTime<Utc>,
        event_context: Option<String>,
        asked_by: Option<AskerAttribution>,
    ) -> CowResult<AutomationRun> {
        let run = AutomationRun::new(automation.id.clone(), trigger, scheduled_for);
        self.store.create_automation_run(&run).await?;
        self.continue_recorded_run(automation, trigger, event_context, asked_by, run.id)
            .await
    }

    async fn continue_recorded_run(
        &self,
        automation: &Automation,
        trigger: AutomationRunTrigger,
        event_context: Option<String>,
        event_asked_by: Option<AskerAttribution>,
        run_id: AutomationRunId,
    ) -> CowResult<AutomationRun> {
        let mut run = self
            .store
            .get_automation_run(&run_id)
            .await?
            .ok_or_else(|| CowError::Storage(format!("automation run '{run_id}' vanished")))?;

        // The precheck runs only before a scheduled attempt; a manual run or a
        // connector event already states that there is something to do.
        if trigger == AutomationRunTrigger::Scheduled {
            if let Some(precheck) = &automation.precheck {
                let dir = self.host.precheck_dir(&automation.workspace_id);
                let result = run_precheck(precheck, dir.as_deref()).await;
                if !result.success {
                    run.outcome = AutomationRunOutcome::SkippedPrecheck;
                    run.detail = Some(result.detail.clone());
                    run.precheck_exit_code = result.exit_code;
                    run.precheck_output = result.output;
                    run.finished_at = Some(Utc::now());
                    self.store.update_automation_run(&run).await?;
                    info!(
                        automation = %automation.id,
                        "Scheduled automation skipped by its precheck"
                    );
                    return Ok(run);
                }
            }
        }

        let requester_id = UserId::new(automation.created_by.clone());
        let reservation = match self
            .host
            .reserve(&automation.workspace_id, &requester_id)
            .await
        {
            Ok(Some(reservation)) => reservation,
            Ok(None) => {
                run.outcome = AutomationRunOutcome::SkippedBudget;
                run.detail = Some("the requester account has no available credit".to_string());
                run.finished_at = Some(Utc::now());
                self.store.update_automation_run(&run).await?;
                return Ok(run);
            }
            Err(error) => {
                run.outcome = AutomationRunOutcome::Failed;
                run.detail = Some(format!("could not check the budget: {error}"));
                run.finished_at = Some(Utc::now());
                self.store.update_automation_run(&run).await?;
                return Ok(run);
            }
        };

        let description = match &event_context {
            Some(context) => format!("{}\n\n{context}", automation.prompt),
            None => automation.prompt.clone(),
        };
        let mut task = Task::new(description, "A completed result for the automation")
            .with_title(automation.name.clone())
            .assign_to(automation.assignee.clone())
            .from_source(TaskSource::Automation);
        if let Some(channel_id) = &automation.channel_id {
            task = task.with_channel(channel_id.clone());
        }
        if let Some(attribution) = &event_asked_by {
            task = task.with_asked_by(attribution.clone());
        }
        if let Err(error) = self
            .store
            .create_task(
                &automation.workspace_id,
                automation.channel_id.as_ref(),
                &task,
            )
            .await
        {
            warn!(automation = %automation.id, %error, "could not store an automation task");
            run.outcome = AutomationRunOutcome::Failed;
            run.detail = Some(format!("could not store the task: {error}"));
            run.finished_at = Some(Utc::now());
            self.store.update_automation_run(&run).await?;
            self.release(
                &automation.workspace_id,
                &requester_id,
                reservation,
                &task.id,
            )
            .await;
            return Ok(run);
        }
        run.task_id = Some(task.id.clone());
        self.store.update_automation_run(&run).await?;

        let requester = AssignmentRequester::User(automation.created_by.clone());
        let outcome = self
            .host
            .execute_task(
                &automation.workspace_id,
                &task,
                automation.approval_level,
                requester,
            )
            .await;

        let succeeded = outcome.is_ok();
        self.host
            .settle(
                &automation.workspace_id,
                &requester_id,
                reservation,
                &task.id,
                succeeded,
            )
            .await
            .unwrap_or_else(|error| {
                warn!(automation = %automation.id, %error, "could not settle an automation run");
            });

        match outcome {
            Ok(output) => {
                // Execution succeeded. Keep that separate from the channel
                // delivery below, so a failed post is a visible warning on a
                // successful run and can be retried without running the task
                // again (issue #375).
                run.outcome = AutomationRunOutcome::Ran;
                run.finished_at = Some(Utc::now());
                self.store.update_automation_run(&run).await?;
                if let Some(channel_id) = &automation.channel_id {
                    if !output.trim().is_empty() {
                        let channels = ChannelService::new(self.store.clone(), self.bus.clone());
                        match channels
                            .post_message(
                                channel_id,
                                Sender::Agent(automation.assignee.clone()),
                                output,
                            )
                            .await
                        {
                            Ok(_) => {
                                run.delivery_error = None;
                            }
                            Err(error) => {
                                warn!(
                                    automation = %automation.id,
                                    %error,
                                    "could not post an automation result to its channel"
                                );
                                run.delivery_error = Some(error.to_string());
                                self.store.update_automation_run(&run).await?;
                            }
                        }
                    }
                }
            }
            Err(error) => {
                run.outcome = AutomationRunOutcome::Failed;
                run.detail = Some(error.to_string());
                run.finished_at = Some(Utc::now());
                self.store.update_automation_run(&run).await?;
            }
        }
        info!(
            automation = %automation.id,
            outcome = run.outcome.as_str(),
            "Automation run finished"
        );
        Ok(run)
    }

    async fn release(
        &self,
        workspace_id: &WorkspaceId,
        requester: &UserId,
        reservation: Reservation,
        task_id: &TaskId,
    ) {
        if let Err(error) = self
            .host
            .settle(workspace_id, requester, reservation, task_id, false)
            .await
        {
            warn!(%error, "could not release an automation run's budget hold");
        }
    }
}

fn event_matches(trigger: &AutomationEventTrigger, event: &ConnectorEvent) -> bool {
    if !trigger.kind.matches(event.addresses_bot) {
        return false;
    }
    match trigger.platform {
        Some(platform) => platform == event.platform,
        None => true,
    }
}

/// The outcome of one precheck command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrecheckResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    /// Combined output tail, bounded to [`MAX_PRECHECK_OUTPUT_CHARS`].
    pub output: Option<String>,
    /// What to record as the run's detail.
    pub detail: String,
    /// The shell that executed the command (`cmd /C` or `sh -c`).
    pub shell: &'static str,
}

/// Run a precheck shell command with its timeout.
pub async fn run_precheck(
    precheck: &AutomationPrecheck,
    dir: Option<&std::path::Path>,
) -> PrecheckResult {
    let shell = cowbot_core::automation::precheck_shell_label();
    let mut command = shell_command(&precheck.command);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command.kill_on_drop(true);
    command.stdin(std::process::Stdio::null());
    let timeout = std::time::Duration::from_secs(u64::from(precheck.timeout_seconds.max(1)));
    match tokio::time::timeout(timeout, command.output()).await {
        Err(_) => PrecheckResult {
            success: false,
            exit_code: None,
            timed_out: true,
            output: None,
            detail: format!("precheck timed out after {} s", precheck.timeout_seconds),
            shell,
        },
        Ok(Err(error)) => PrecheckResult {
            success: false,
            exit_code: None,
            timed_out: false,
            output: None,
            detail: format!("precheck could not start: {error}"),
            shell,
        },
        Ok(Ok(output)) => {
            let exit_code = output.status.code();
            let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.trim().is_empty() {
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push_str(&stderr);
            }
            let tail = tail_chars(combined.trim_end(), MAX_PRECHECK_OUTPUT_CHARS);
            let success = output.status.success();
            PrecheckResult {
                success,
                exit_code,
                timed_out: false,
                output: (!tail.is_empty()).then_some(tail),
                detail: if success {
                    "precheck exited 0".to_string()
                } else {
                    match exit_code {
                        Some(code) => format!("precheck exited with code {code}"),
                        None => "precheck was terminated by a signal".to_string(),
                    }
                },
                shell,
            }
        }
    }
}

fn shell_command(command: &str) -> tokio::process::Command {
    if cfg!(windows) {
        let mut cmd = tokio::process::Command::new("cmd");
        cmd.arg("/C").arg(command);
        cmd
    } else {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(command);
        cmd
    }
}

fn tail_chars(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_string();
    }
    text.chars().skip(count - limit).collect()
}

/// Build a `ConnectorEvents` hook that dispatches to `engine` from a fresh
/// task, so the inbound pipeline never waits for an automation run.
pub struct EngineEventHook {
    store: Store,
    engine: AutomationEngine,
}

impl EngineEventHook {
    pub fn new(store: Store, engine: AutomationEngine) -> Self {
        Self { store, engine }
    }
}

impl ConnectorEvents for EngineEventHook {
    fn message_stored(&self, workspace_id: WorkspaceId, event: ConnectorEvent) {
        let engine = self.engine.clone();
        let store = self.store.clone();
        tokio::spawn(async move {
            // Skip the lookup when the workspace has no event automations, so
            // an ordinary IM message costs one indexed query at most.
            match store.list_automations(&workspace_id).await {
                Ok(automations) if automations.iter().any(|a| a.enabled && a.event.is_some()) => {}
                Ok(_) => return,
                Err(error) => {
                    warn!(%error, "could not list automations for a connector event");
                    return;
                }
            }
            if let Err(error) = engine.dispatch_event(&workspace_id, event).await {
                warn!(%error, "connector-event automations could not run");
            }
        });
    }
}

/// The origin a scheduled run's assignment carries in the assignment tree.
pub const AUTOMATION_ORIGIN: AssignmentOrigin = AssignmentOrigin::Routine;

#[cfg(test)]
mod tests;
