//! Local automation runtime, engine ticker, and host (ADR-0090).
//!
//! A child module of `local.rs` so the runtime holder and host keep access to
//! `LocalClient`'s private fields after the source split (ADR-0095).

use super::*;

pub struct LocalAutomationRuntime {
    pub llm: Arc<dyn LlmProvider>,
    pub tools: ToolRegistry,
    pub model: String,
    pub use_model_permissions: bool,
    pub precheck_dir: Option<std::path::PathBuf>,
}

impl Default for LocalAutomationRuntime {
    fn default() -> Self {
        Self {
            llm: Arc::new(cowbot_llm::MockLlmProvider::echo()),
            tools: ToolRegistry::new(),
            model: "mock".to_string(),
            use_model_permissions: false,
            precheck_dir: None,
        }
    }
}

impl LocalClient {
    /// Set the model provider and tools local automation runs use.
    pub fn set_automation_runtime(&self, runtime: LocalAutomationRuntime) {
        *self
            .automation_runtime
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = runtime;
    }

    fn automation_runtime(&self) -> LocalAutomationRuntime {
        let guard = self
            .automation_runtime
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        LocalAutomationRuntime {
            llm: guard.llm.clone(),
            tools: guard.tools.clone(),
            model: guard.model.clone(),
            use_model_permissions: guard.use_model_permissions,
            precheck_dir: guard.precheck_dir.clone(),
        }
    }

    /// The engine that runs automations in this local process.
    pub fn automation_engine(&self) -> AutomationEngine {
        AutomationEngine::with_state(
            self.store.clone(),
            self.bus.clone(),
            Arc::new(LocalAutomationHost {
                client: self.clone_for_host(),
            }),
            self.automation_state.clone(),
        )
    }

    /// A cheap clone that shares every service and the runtime holder.
    fn clone_for_host(&self) -> LocalClient {
        LocalClient {
            store: self.store.clone(),
            bus: self.bus.clone(),
            session: self.session.clone(),
            channels: self.channels.clone(),
            channel_agents: self.channel_agents.clone(),
            conversations: self.conversations.clone(),
            templates: self.templates.clone(),
            tasks: self.tasks.clone(),
            assignments: self.assignments.clone(),
            approvals: self.approvals.clone(),
            agents: self.agents.clone(),
            permissions: self.permissions.clone(),
            memory: self.memory.clone(),
            preview: self.preview.clone(),
            prompt_snapshots: self.prompt_snapshots.clone(),
            session_decisions: self.session_decisions.clone(),
            worktrees: self.worktrees.clone(),
            automations: self.automations.clone(),
            automation_runtime: self.automation_runtime.clone(),
            automation_state: self.automation_state.clone(),
        }
    }

    /// Test a precheck command in the profile's precheck directory (issue #367).
    pub async fn run_precheck_test(
        &self,
        precheck: &cowbot_core::automation::AutomationPrecheck,
    ) -> cowbot_service::PrecheckResult {
        let dir = self.automation_runtime().precheck_dir;
        cowbot_service::run_precheck(precheck, dir.as_deref()).await
    }

    /// Retry posting a failed run's output without re-running the agent.
    pub async fn retry_automation_delivery(
        &self,
        automation_id: &AutomationId,
        run_id: &cowbot_core::automation::AutomationRunId,
    ) -> CowResult<cowbot_core::automation::AutomationRun> {
        self.require_automation(automation_id).await?;
        self.automations.retry_delivery(automation_id, run_id).await
    }

    /// Desktop startup owns this profile exclusively, before its first tick.
    pub async fn reconcile_automation_runs(&self) -> CowResult<u64> {
        self.store.finish_interrupted_automation_runs().await
    }

    /// Mark the profile busy while the host hands work to the automation
    /// engine (an automation tick or a manual run).
    pub fn begin_automation_dispatch(&self) -> impl Drop {
        self.automation_state.begin_dispatch()
    }

    pub fn automation_work_in_flight(&self) -> bool {
        self.automation_state.work_in_flight()
    }

    /// Tick local automations once at `now`, waiting for the runs to finish.
    ///
    /// The desktop's local ticker calls this; tests use it directly.
    pub async fn tick_automations(&self, now: chrono::DateTime<chrono::Utc>) -> CowResult<usize> {
        self.automation_engine().tick(now).await
    }

    /// Tick local automations once at `now` without waiting for the runs.
    ///
    /// The desktop's per-window local ticker uses this so one slow run never
    /// holds up the next tick.
    pub async fn tick_automations_detached(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> CowResult<usize> {
        self.automation_engine().tick_detached(now).await
    }

    /// Start local automation ticks in the background until the returned task
    /// is aborted. Only the desktop runs this: the CLI is not a daemon.
    pub fn spawn_automation_ticker(
        &self,
        interval: std::time::Duration,
    ) -> tokio::task::JoinHandle<()> {
        let engine = self.automation_engine();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                if let Err(error) = engine.tick_detached(chrono::Utc::now()).await {
                    warn!(%error, "local automation tick failed");
                }
            }
        })
    }

    /// This client as the automation host.
    pub fn automation_host(self: &Arc<Self>) -> Arc<dyn AutomationHost> {
        Arc::new(LocalAutomationHost {
            client: self.clone_for_host(),
        })
    }

    /// Refuse an automation that belongs to another workspace, the same 404
    /// shape every other local read uses for a missing id.
    async fn require_automation(&self, id: &AutomationId) -> CowResult<Automation> {
        match self.automations.get(id).await? {
            Some(automation) if automation.workspace_id == self.session.workspace.id => {
                Ok(automation)
            }
            _ => Err(CowError::NotFound(format!(
                "automation '{id}' was not found"
            ))),
        }
    }
}

/// Executes automation runs in the local process (ADR-0090).
struct LocalAutomationHost {
    client: LocalClient,
}

#[async_trait]
impl AutomationHost for LocalAutomationHost {
    async fn execute_task(
        &self,
        workspace_id: &WorkspaceId,
        task: &Task,
        approval_level: ApprovalLevel,
        requester: AssignmentRequester,
    ) -> CowResult<String> {
        if workspace_id != &self.client.session.workspace.id {
            return Err(CowError::NotFound(format!(
                "workspace '{}' is not open in this runtime",
                workspace_id
            )));
        }
        let stored = self
            .client
            .store
            .get_task(&task.id)
            .await?
            .ok_or_else(|| CowError::Task(format!("task '{}' was not found", task.id)))?;
        let assignee = stored
            .assigned_agent
            .clone()
            .ok_or_else(|| CowError::Task(format!("task '{}' has no assignee", stored.id)))?;
        let profile = self
            .client
            .store
            .get_agent(&assignee)
            .await?
            .ok_or_else(|| CowError::Task(format!("agent '{}' was not found", assignee.0)))?;
        let runtime = self.client.automation_runtime();
        let agent = AgentInstance::new(profile, runtime.llm, runtime.tools, &runtime.model);
        let options = CrewRunOptions {
            approval_level,
            channel_id: stored.channel_id.clone(),
            max_concurrency: 1,
            use_model_permissions: runtime.use_model_permissions,
            capture_plan_task: None,
            approval_timeout: None,
        };
        self.client
            .execute_existing_task(&stored, agent, options, requester, AUTOMATION_ORIGIN)
            .await
    }

    fn precheck_dir(&self, _workspace_id: &WorkspaceId) -> Option<std::path::PathBuf> {
        self.client.automation_runtime().precheck_dir
    }
}

impl LocalClient {
    pub(super) async fn list_automations_impl(&self) -> CowResult<Vec<Automation>> {
        self.automations.list(&self.session.workspace.id).await
    }

    pub(super) async fn get_automation_impl(
        &self,
        id: &AutomationId,
    ) -> CowResult<Option<Automation>> {
        match self.automations.get(id).await? {
            Some(automation) if automation.workspace_id == self.session.workspace.id => {
                Ok(Some(automation))
            }
            _ => Ok(None),
        }
    }

    pub(super) async fn create_automation_impl(
        &self,
        new: &cowbot_core::automation::NewAutomation,
    ) -> CowResult<Automation> {
        self.automations
            .create(
                &self.session.workspace.id,
                new.clone(),
                self.session.user.id.0.clone(),
            )
            .await
    }

    pub(super) async fn update_automation_impl(
        &self,
        id: &AutomationId,
        update: &cowbot_core::automation::AutomationUpdate,
    ) -> CowResult<Automation> {
        self.require_automation(id).await?;
        self.automations.update(id, update).await
    }

    pub(super) async fn delete_automation_impl(&self, id: &AutomationId) -> CowResult<()> {
        self.require_automation(id).await?;
        self.automations.delete(id).await
    }

    pub(super) async fn list_automation_runs_impl(
        &self,
        id: &AutomationId,
        limit: u32,
    ) -> CowResult<Vec<cowbot_core::automation::AutomationRun>> {
        self.require_automation(id).await?;
        self.automations.runs(id, limit).await
    }

    pub(super) async fn run_automation_now_impl(
        &self,
        id: &AutomationId,
    ) -> CowResult<cowbot_core::automation::AutomationRun> {
        self.require_automation(id).await?;
        self.automation_engine().run_now(id).await
    }

    pub(super) async fn test_automation_precheck_impl(
        &self,
        precheck: &cowbot_core::automation::AutomationPrecheck,
    ) -> CowResult<crate::PrecheckOutcome> {
        let result = self.run_precheck_test(precheck).await;
        Ok(crate::PrecheckOutcome {
            success: result.success,
            exit_code: result.exit_code,
            timed_out: result.timed_out,
            output: result.output,
            detail: result.detail,
            shell: result.shell.to_string(),
        })
    }
}
