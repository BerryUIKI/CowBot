//! Server-side automation execution and the ticker that drives it (ADR-0090).
//!
//! The engine lives in `cowbot-service`; this module is the host behind it.
//! [`ExecutorHost`] runs a task through the deployment's `TurnExecutor` — the
//! same provider, tool profile, approvals, and credit settle a channel turn
//! uses — and the ticker loop calls [`cowbot_service::AutomationEngine::tick_detached`]
//! on an interval.

use std::sync::Arc;

use async_trait::async_trait;
use cowbot_bus::EventBus;
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::assignment::{AssignmentOrigin, AssignmentRequester};
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::{UserId, WorkspaceId};
use cowbot_core::task::{Task, TaskId};
use cowbot_service::{
    AssignmentScheduler, AutomationEngine, AutomationHost, CrewRunOptions, Reservation,
    SessionDecisions, TurnUsage, AUTOMATION_ORIGIN,
};
use cowbot_store::Store;
use tracing::{info, warn};

use crate::turn_executor::TurnExecutor;

/// How often the server scans for due automations.
pub const TICK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// The `AutomationHost` backed by the deployment's turn executor.
pub struct ExecutorHost {
    store: Store,
    bus: EventBus,
    executor: Arc<TurnExecutor>,
}

impl ExecutorHost {
    pub fn new(store: Store, bus: EventBus, executor: Arc<TurnExecutor>) -> Self {
        Self {
            store,
            bus,
            executor,
        }
    }
}

#[async_trait]
impl AutomationHost for ExecutorHost {
    async fn execute_task(
        &self,
        workspace_id: &WorkspaceId,
        task: &Task,
        approval_level: ApprovalLevel,
        requester: AssignmentRequester,
    ) -> CowResult<String> {
        let stored = self
            .store
            .get_task(&task.id)
            .await?
            .ok_or_else(|| CowError::Task(format!("task '{}' was not found", task.id)))?;
        let assignee = stored
            .assigned_agent
            .clone()
            .ok_or_else(|| CowError::Task(format!("task '{}' has no assignee", stored.id)))?;
        let profile = self
            .store
            .get_agent(&assignee)
            .await?
            .ok_or_else(|| CowError::Task(format!("agent '{}' was not found", assignee.0)))?;

        let options = CrewRunOptions {
            approval_level,
            channel_id: stored.channel_id.clone(),
            max_concurrency: 1,
            use_model_permissions: false,
            capture_plan_task: None,
            approval_timeout: Some(self.executor.approval_timeout()),
        };
        let mut scheduler = AssignmentScheduler::new(
            self.store.clone(),
            self.bus.clone(),
            workspace_id.clone(),
            1,
        )
        .with_scope()
        .with_session_decisions(Some(self.executor.session_decisions()))
        .with_approval_timeout(Some(self.executor.approval_timeout()))
        .with_task_memory()
        .with_turns(self.executor.turns(workspace_id));
        scheduler.register_agent(
            profile.clone(),
            self.executor.provider(),
            self.executor.tools(),
            self.executor.model(),
        );
        let origin: AssignmentOrigin = AUTOMATION_ORIGIN;
        scheduler
            .enqueue(&stored, requester, origin, &options)
            .await?;
        let completed = scheduler.run_until_idle().await?;
        completed
            .get(&stored.id)
            .cloned()
            .ok_or_else(|| CowError::Task(format!("task '{}' did not complete", stored.id)))
    }

    fn precheck_dir(&self, _workspace_id: &WorkspaceId) -> Option<std::path::PathBuf> {
        Some(self.executor.workspace_root().to_path_buf())
    }

    async fn reserve(
        &self,
        _workspace_id: &WorkspaceId,
        requester: &UserId,
    ) -> CowResult<Option<Reservation>> {
        self.executor.reserve_automation(requester).await
    }

    async fn settle(
        &self,
        _workspace_id: &WorkspaceId,
        requester: &UserId,
        reservation: Reservation,
        task_id: &TaskId,
        succeeded: bool,
    ) -> CowResult<()> {
        self.executor
            .settle_automation(requester, reservation, task_id, succeeded)
            .await
    }
}

impl TurnExecutor {
    /// Run an automation attempt through this executor, without billing.
    ///
    /// The server's `ExecutorHost` uses this so the provider, tools, approval
    /// timeout, and session decisions are the executor's own (ADR-0090).
    pub(crate) fn provider(&self) -> Arc<dyn cowbot_llm::LlmProvider> {
        self.llm.clone()
    }

    /// The tool profile this deployment gives every turn.
    pub(crate) fn tools(&self) -> cowbot_tools::ToolRegistry {
        self.tools.clone()
    }

    /// The process-wide session approval decisions.
    pub(crate) fn session_decisions(&self) -> Arc<SessionDecisions> {
        self.session_decisions.clone()
    }

    /// The workspace's shared turn runner, so an automation turn is visible
    /// on the workspace stream the same way a channel turn is.
    pub(crate) fn turns(&self, workspace_id: &WorkspaceId) -> Arc<cowbot_service::TurnRunner> {
        self.service(workspace_id).turns()
    }

    /// Hold the worst-case cost of an automation run against the creator.
    pub(crate) async fn reserve_automation(
        &self,
        requester: &UserId,
    ) -> CowResult<Option<Reservation>> {
        if !self.credits.policy().is_enforced() {
            return Ok(Some(Reservation::none()));
        }
        crate::config::require_model_price(self.credits.prices(), &self.model)
            .map_err(CowError::Config)?;
        let (prompt_bound, output_bound) = self.turn_bounds();
        self.credits
            .reserve(requester, &self.model, prompt_bound, output_bound)
            .await
    }

    /// Settle or release an automation run's hold from the task's usage rows.
    pub(crate) async fn settle_automation(
        &self,
        requester: &UserId,
        reservation: Reservation,
        task_id: &TaskId,
        succeeded: bool,
    ) -> CowResult<()> {
        if !self.credits.policy().is_enforced() {
            return Ok(());
        }
        // A failed run is charged for what it spent too; usage rows are written
        // by the agent loop as calls complete, so they are the truth either way.
        let _ = succeeded;
        let totals = self.store.sum_llm_usage_for_task(task_id).await?;
        let usage = TurnUsage {
            uncached_input_tokens: totals.uncached_input_tokens,
            cached_input_tokens: totals
                .cached_input_tokens
                .saturating_add(totals.cache_write_input_tokens),
            output_tokens: totals.output_tokens,
        };
        let cost = self.credits.price(&self.model).cost_uc(
            usage.uncached_input_tokens,
            usage.cached_input_tokens,
            usage.output_tokens,
        );
        if cost == 0 {
            self.credits.release(requester, reservation).await?;
        } else {
            // The task id is the ledger reference, so a repeated settle for one
            // attempt is a no-op.
            if self
                .credits
                .settle(requester, reservation, &self.model, usage, &task_id.0)
                .await?
                .is_none()
            {
                self.credits.release(requester, reservation).await?;
            }
        }
        Ok(())
    }
}

/// Build the server's automation engine.
pub fn engine(store: Store, bus: EventBus, executor: Arc<TurnExecutor>) -> AutomationEngine {
    let host = Arc::new(ExecutorHost::new(store.clone(), bus.clone(), executor));
    AutomationEngine::new(store, bus, host)
}

/// Start the ticker that drives scheduled automations in this process.
///
/// Returns the handle so `main` can keep it alive for the life of the server.
pub fn spawn_ticker(engine: AutomationEngine) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(TICK_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            match engine.tick_detached(chrono::Utc::now()).await {
                Ok(0) => {}
                Ok(count) => info!(started = count, "Scheduled automation runs started"),
                Err(error) => warn!(%error, "Automation tick failed"),
            }
        }
    })
}
