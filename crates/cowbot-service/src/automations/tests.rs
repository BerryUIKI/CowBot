//! Tests for the automation service (split from `automations.rs`, ADR-0095).

use super::*;
use cowbot_core::automation::{
    AutomationEventKind, AutomationPrecheck, AutomationRunTrigger, AutomationSchedule,
};

#[test]
fn event_matching_checks_kind_and_platform() {
    let event = ConnectorEvent {
        platform: IntegrationKind::Slack,
        channel_id: ChannelId::new("c1"),
        event_id: "e1".into(),
        author_name: "Ada".into(),
        text: "hi".into(),
        addresses_bot: false,
        occurred_at: Utc::now(),
        asked_by: None,
    };
    let mention = AutomationEventTrigger::new(AutomationEventKind::Mention);
    let message = AutomationEventTrigger::new(AutomationEventKind::Message);
    assert!(!event_matches(&mention, &event));
    assert!(event_matches(&message, &event));
    assert!(!event_matches(
        &message.clone().on_platform(IntegrationKind::Telegram),
        &event
    ));
    assert!(event_matches(
        &message.clone().on_platform(IntegrationKind::Slack),
        &event
    ));

    let addressed = ConnectorEvent {
        addresses_bot: true,
        ..event
    };
    assert!(event_matches(&mention, &addressed));
}

#[test]
fn schedule_helpers_come_from_core() {
    // A smoke check that the re-exports are usable from the engine.
    let schedule = AutomationSchedule {
        expression: "FREQ=DAILY;BYHOUR=9;BYMINUTE=0".into(),
        timezone: "UTC".into(),
    };
    let after = DateTime::parse_from_rfc3339("2026-12-16T08:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let next = next_occurrence(&schedule, after).unwrap().unwrap();
    assert_eq!(next.to_rfc3339(), "2026-12-16T09:00:00+00:00");
    let _ = AutomationPrecheck::new("true");
    let _ = AutomationRunTrigger::Manual;
    let _ = AutomationId::new("x");
    let _ = AutomationRunOutcome::Ran;
}

#[test]
fn precheck_result_tails_long_output() {
    let long = "x".repeat(MAX_PRECHECK_OUTPUT_CHARS + 50);
    let tail = tail_chars(&long, MAX_PRECHECK_OUTPUT_CHARS);
    assert_eq!(tail.chars().count(), MAX_PRECHECK_OUTPUT_CHARS);
}

#[tokio::test]
async fn precheck_exit_zero_continues_and_nonzero_skips() {
    let ok = run_precheck(&AutomationPrecheck::new("exit 0"), None).await;
    assert!(ok.success);
    assert_eq!(ok.exit_code, Some(0));

    let skipped = run_precheck(
        &AutomationPrecheck::new(if cfg!(windows) {
            "echo nope& exit 3"
        } else {
            "echo nope; exit 3"
        }),
        None,
    )
    .await;
    assert!(!skipped.success);
    assert_eq!(skipped.exit_code, Some(3));
    assert_eq!(skipped.output.as_deref(), Some("nope"));
    assert!(skipped.detail.contains("3"));
}

#[tokio::test]
async fn precheck_timeout_skips() {
    let started = std::time::Instant::now();
    let timed_out = run_precheck(
        &AutomationPrecheck::new(if cfg!(windows) {
            "ping -n 6 127.0.0.1 >nul"
        } else {
            "sleep 5"
        })
        .with_timeout(1),
        None,
    )
    .await;
    assert!(!timed_out.success);
    assert!(timed_out.timed_out);
    assert!(timed_out.detail.contains("timed out"));
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
}

#[tokio::test]
async fn precheck_runs_in_the_given_directory() {
    let dir = tempfile::tempdir().unwrap();
    let result = run_precheck(
        &AutomationPrecheck::new(if cfg!(windows) { "cd" } else { "pwd" }),
        Some(dir.path()),
    )
    .await;
    assert!(result.success);
    let printed = result.output.unwrap_or_default();
    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    // macOS temp dirs live under /var, a symlink of /private/var.
    assert!(
        printed.contains(canonical.to_str().unwrap())
            || printed.contains(dir.path().to_str().unwrap()),
        "{printed}"
    );
}

use std::sync::atomic::{AtomicUsize, Ordering};

/// A host that records what it was asked to run and never touches a model.
struct FakeHost {
    calls: AtomicUsize,
    fail: bool,
    output: String,
    reserved: AtomicUsize,
    settled: AtomicUsize,
    dir: Option<PathBuf>,
}

impl FakeHost {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            fail: false,
            output: "Automation output".to_string(),
            reserved: AtomicUsize::new(0),
            settled: AtomicUsize::new(0),
            dir: None,
        }
    }
}

#[async_trait]
impl AutomationHost for FakeHost {
    async fn execute_task(
        &self,
        _workspace_id: &WorkspaceId,
        _task: &Task,
        _approval_level: ApprovalLevel,
        _requester: AssignmentRequester,
    ) -> CowResult<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            Err(CowError::Task("the provider failed".into()))
        } else {
            Ok(self.output.clone())
        }
    }

    fn precheck_dir(&self, _workspace_id: &WorkspaceId) -> Option<PathBuf> {
        self.dir.clone()
    }

    async fn reserve(
        &self,
        _workspace_id: &WorkspaceId,
        _requester: &UserId,
    ) -> CowResult<Option<Reservation>> {
        self.reserved.fetch_add(1, Ordering::SeqCst);
        Ok(Some(Reservation::none()))
    }

    async fn settle(
        &self,
        _workspace_id: &WorkspaceId,
        _requester: &UserId,
        _reservation: Reservation,
        _task_id: &TaskId,
        _succeeded: bool,
    ) -> CowResult<()> {
        self.settled.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

struct Setup {
    store: Store,
    bus: EventBus,
    workspace_id: WorkspaceId,
    agent_id: AgentId,
    user_id: String,
}

async fn setup() -> Setup {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let context = crate::bootstrap_local(&store).await.unwrap();
    let agent = cowbot_core::agent::AgentProfile::new("Runner", "Run work", "Goal", "Careful");
    store
        .upsert_agent(&context.workspace.id, &agent)
        .await
        .unwrap();
    Setup {
        store,
        bus: EventBus::default_bus(),
        workspace_id: context.workspace.id,
        agent_id: agent.id,
        user_id: context.user.id.0,
    }
}

fn schedule(expression: &str) -> AutomationSchedule {
    AutomationSchedule {
        expression: expression.into(),
        timezone: "UTC".into(),
    }
}

async fn create(setup: &Setup, new: NewAutomation) -> Automation {
    AutomationService::new(setup.store.clone(), setup.bus.clone())
        .create(&setup.workspace_id, new, setup.user_id.clone())
        .await
        .unwrap()
}

fn engine(setup: &Setup, host: Arc<FakeHost>) -> AutomationEngine {
    AutomationEngine::new(setup.store.clone(), setup.bus.clone(), host)
}

async fn scheduled(setup: &Setup, name: &str) -> Automation {
    let mut new = NewAutomation::new(name, "Test", setup.agent_id.clone());
    new.schedule = Some(schedule("FREQ=DAILY;BYHOUR=9;BYMINUTE=0"));
    create(setup, new).await
}

#[tokio::test]
async fn stale_claims_cannot_undo_edits_or_dispatch_twice() {
    let setup = setup().await;
    let engine = engine(&setup, Arc::new(FakeHost::new()));
    let original = scheduled(&setup, "Job").await;
    let due = original.next_run_at.unwrap();
    let edited = engine
        .services()
        .update(
            &original.id,
            &AutomationUpdate {
                prompt: Some("changed".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(engine.claim_one(original, due).await.unwrap().is_none());
    let paused = engine
        .services()
        .set_enabled(&edited.id, false)
        .await
        .unwrap();
    assert!(engine.claim_one(edited, due).await.unwrap().is_none());
    assert_eq!(
        engine.services().get(&paused.id).await.unwrap().unwrap(),
        paused
    );
    let enabled = engine
        .services()
        .set_enabled(&paused.id, true)
        .await
        .unwrap();
    let claim = engine
        .claim_one(enabled.clone(), due)
        .await
        .unwrap()
        .unwrap();
    assert!(setup
        .store
        .update_automation(&enabled, enabled.updated_at)
        .await
        .is_err());
    drop(claim);
    assert!(engine.claim_one(enabled, due).await.unwrap().is_none());
}

#[tokio::test]
async fn failed_claim_does_not_strand_the_batch() {
    let setup = setup().await;
    let host = Arc::new(FakeHost::new());
    let engine = engine(&setup, host.clone());
    let first = scheduled(&setup, "One").await;
    scheduled(&setup, "Two").await;
    let due = first.next_run_at.unwrap();
    sqlx::query(
        "CREATE TRIGGER fail_second BEFORE UPDATE ON automations
        WHEN OLD.id = (SELECT max(id) FROM automations)
        BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(setup.store.pool())
    .await
    .unwrap();
    assert_eq!(engine.tick(due).await.unwrap(), 1);
    sqlx::query("DROP TRIGGER fail_second")
        .execute(setup.store.pool())
        .await
        .unwrap();
    assert_eq!(engine.tick(due).await.unwrap(), 1);
    assert_eq!(host.calls.load(Ordering::SeqCst), 2);
    assert!(engine.state.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn detached_runs_and_dropped_claims_release_activity() {
    let setup = setup().await;
    let state = AutomationRunState::default();
    let engine = AutomationEngine::with_state(
        setup.store.clone(),
        setup.bus.clone(),
        Arc::new(FakeHost::new()),
        state.clone(),
    );
    let job = scheduled(&setup, "Job").await;
    let claimed = engine.claim_due(job.next_run_at.unwrap()).await.unwrap();
    assert!(state.work_in_flight());
    drop(claimed);
    assert!(!state.work_in_flight());
    assert!(engine.state.running.lock().unwrap().is_empty());
    engine.run_now_detached(&job.id).await.unwrap();
    assert!(state.work_in_flight());
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while state.work_in_flight() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn tick_runs_a_due_automation_once_and_advances_the_schedule() {
    let setup = setup().await;
    let new = NewAutomation {
        schedule: Some(schedule("FREQ=DAILY;BYHOUR=9;BYMINUTE=0")),
        ..NewAutomation::new("Daily", "Do the daily thing", setup.agent_id.clone())
    };
    let automation = create(&setup, new).await;
    let host = Arc::new(FakeHost::new());
    let engine = engine(&setup, host.clone());
    let due = automation.next_run_at.unwrap();

    // Nothing is due before the stored occurrence.
    assert_eq!(
        engine
            .tick(due - chrono::Duration::minutes(1))
            .await
            .unwrap(),
        0
    );
    assert_eq!(host.calls.load(Ordering::SeqCst), 0);

    assert_eq!(engine.tick(due).await.unwrap(), 1);
    assert_eq!(host.calls.load(Ordering::SeqCst), 1);
    assert_eq!(host.reserved.load(Ordering::SeqCst), 1);
    assert_eq!(host.settled.load(Ordering::SeqCst), 1);

    let runs = setup
        .store
        .list_automation_runs(&automation.id, 10)
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, AutomationRunOutcome::Ran);
    assert!(runs[0].task_id.is_some());

    let updated = setup
        .store
        .get_automation(&automation.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.next_run_at, Some(due + chrono::Duration::days(1)));
    assert!(updated.last_run_at.is_some());

    // A second tick at the same instant does nothing: the occurrence was
    // claimed.
    assert_eq!(engine.tick(due).await.unwrap(), 0);
    assert_eq!(host.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_due_automation_past_grace_is_recorded_as_missed_without_running() {
    let setup = setup().await;
    let mut new = NewAutomation::new("Daily", "Do the daily thing", setup.agent_id.clone());
    new.schedule = Some(schedule("FREQ=DAILY;BYHOUR=9;BYMINUTE=0"));
    new.missed_run_grace_minutes = 30;
    let automation = create(&setup, new).await;
    let host = Arc::new(FakeHost::new());
    let engine = engine(&setup, host.clone());
    let due = automation.next_run_at.unwrap();

    let late = due + chrono::Duration::minutes(31);
    assert_eq!(engine.tick(late).await.unwrap(), 0);
    assert_eq!(host.calls.load(Ordering::SeqCst), 0);
    let runs = setup
        .store
        .list_automation_runs(&automation.id, 10)
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, AutomationRunOutcome::SkippedMissed);
    let updated = setup
        .store
        .get_automation(&automation.id)
        .await
        .unwrap()
        .unwrap();
    assert!(updated.next_run_at.unwrap() > late);
}

#[tokio::test]
async fn a_failing_precheck_skips_the_run_and_a_passing_one_continues() {
    let setup = setup().await;
    let mut new = NewAutomation::new("Daily", "Do the daily thing", setup.agent_id.clone());
    new.schedule = Some(schedule("FREQ=DAILY;BYHOUR=9;BYMINUTE=0"));
    new.precheck = Some(AutomationPrecheck::new(if cfg!(windows) {
        "echo nothing& exit 2"
    } else {
        "echo nothing; exit 2"
    }));
    let failing = create(&setup, new).await;
    let host = Arc::new(FakeHost::new());
    let engine = engine(&setup, host.clone());
    let due = failing.next_run_at.unwrap();
    assert_eq!(engine.tick(due).await.unwrap(), 1);
    assert_eq!(host.calls.load(Ordering::SeqCst), 0);
    let runs = setup
        .store
        .list_automation_runs(&failing.id, 10)
        .await
        .unwrap();
    assert_eq!(runs[0].outcome, AutomationRunOutcome::SkippedPrecheck);
    assert_eq!(runs[0].precheck_exit_code, Some(2));
    assert_eq!(runs[0].precheck_output.as_deref(), Some("nothing"));

    // A manual run bypasses the precheck.
    let manual = engine.run_now(&failing.id).await.unwrap();
    assert_eq!(manual.outcome, AutomationRunOutcome::Ran);
    assert_eq!(host.calls.load(Ordering::SeqCst), 1);

    let mut new = NewAutomation::new("Passing", "Do it", setup.agent_id.clone());
    new.schedule = Some(schedule("FREQ=DAILY;BYHOUR=10;BYMINUTE=0"));
    new.precheck = Some(AutomationPrecheck::new("exit 0"));
    let passing = create(&setup, new).await;
    assert_eq!(engine.tick(passing.next_run_at.unwrap()).await.unwrap(), 1);
    assert_eq!(host.calls.load(Ordering::SeqCst), 2);
    let runs = setup
        .store
        .list_automation_runs(&passing.id, 10)
        .await
        .unwrap();
    assert_eq!(runs[0].outcome, AutomationRunOutcome::Ran);
}

#[tokio::test]
async fn a_host_failure_is_recorded_as_failed_and_settles_the_reservation() {
    let setup = setup().await;
    let mut new = NewAutomation::new("Fails", "Do the thing", setup.agent_id.clone());
    new.schedule = Some(schedule("FREQ=DAILY;BYHOUR=9;BYMINUTE=0"));
    let automation = create(&setup, new).await;
    let host = Arc::new(FakeHost {
        fail: true,
        ..FakeHost::new()
    });
    let engine = engine(&setup, host.clone());
    assert_eq!(
        engine.tick(automation.next_run_at.unwrap()).await.unwrap(),
        1
    );
    assert_eq!(host.settled.load(Ordering::SeqCst), 1);
    let runs = setup
        .store
        .list_automation_runs(&automation.id, 10)
        .await
        .unwrap();
    assert_eq!(runs[0].outcome, AutomationRunOutcome::Failed);
    assert!(runs[0]
        .detail
        .as_deref()
        .unwrap()
        .contains("provider failed"));
}

#[tokio::test]
async fn a_connector_event_starts_only_matching_enabled_automations() {
    let setup = setup().await;
    let mut mention = NewAutomation::new("Mentions", "Answer", setup.agent_id.clone());
    mention.event = Some(AutomationEventTrigger::new(AutomationEventKind::Mention));
    let mention = create(&setup, mention).await;

    let mut any = NewAutomation::new("Any", "Log", setup.agent_id.clone());
    any.event = Some(
        AutomationEventTrigger::new(AutomationEventKind::Message)
            .on_platform(IntegrationKind::Slack),
    );
    let any = create(&setup, any).await;

    let mut paused = NewAutomation::new("Paused", "Nothing", setup.agent_id.clone());
    paused.event = Some(AutomationEventTrigger::new(AutomationEventKind::Message));
    paused.enabled = false;
    let paused = create(&setup, paused).await;

    let host = Arc::new(FakeHost::new());
    let engine = engine(&setup, host.clone());
    let event = |platform, addresses_bot| ConnectorEvent {
        platform,
        channel_id: ChannelId::new("c1"),
        event_id: "e1".into(),
        author_name: "Ada".into(),
        text: "hello".into(),
        addresses_bot,
        occurred_at: Utc::now(),
        asked_by: None,
    };

    // A plain Slack message reaches the "any" automation only.
    let runs = engine
        .dispatch_event(&setup.workspace_id, event(IntegrationKind::Slack, false))
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].automation_id, any.id);

    // A mention on another platform reaches the mention automation only.
    let runs = engine
        .dispatch_event(&setup.workspace_id, event(IntegrationKind::Telegram, true))
        .await
        .unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].automation_id, mention.id);
    assert_eq!(runs[0].trigger, AutomationRunTrigger::Event);

    // A paused automation never starts.
    let all = setup
        .store
        .list_automations(&setup.workspace_id)
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    assert!(setup
        .store
        .list_automation_runs(&paused.id, 10)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn an_automation_with_no_credit_is_skipped_and_not_run() {
    struct NoCredit;
    #[async_trait]
    impl AutomationHost for NoCredit {
        async fn execute_task(
            &self,
            _workspace_id: &WorkspaceId,
            _task: &Task,
            _approval_level: ApprovalLevel,
            _requester: AssignmentRequester,
        ) -> CowResult<String> {
            panic!("a run with no credit must not execute");
        }

        async fn reserve(
            &self,
            _workspace_id: &WorkspaceId,
            _requester: &UserId,
        ) -> CowResult<Option<Reservation>> {
            Ok(None)
        }
    }

    let setup = setup().await;
    let mut new = NewAutomation::new("Budget", "Do it", setup.agent_id.clone());
    new.schedule = Some(schedule("FREQ=DAILY;BYHOUR=9;BYMINUTE=0"));
    let automation = create(&setup, new).await;
    let engine = AutomationEngine::new(setup.store.clone(), setup.bus.clone(), Arc::new(NoCredit));
    assert_eq!(
        engine.tick(automation.next_run_at.unwrap()).await.unwrap(),
        1
    );
    let runs = setup
        .store
        .list_automation_runs(&automation.id, 10)
        .await
        .unwrap();
    assert_eq!(runs[0].outcome, AutomationRunOutcome::SkippedBudget);
    assert!(runs[0].task_id.is_none());
}

#[tokio::test]
async fn successful_execution_records_failed_delivery_and_retries_without_rerunning() {
    let setup = setup().await;
    let channel = cowbot_core::channel::Channel::new("results", "");
    setup
        .store
        .create_channel(&setup.workspace_id, &channel)
        .await
        .unwrap();
    let mut new = NewAutomation::new("Posts", "Do it", setup.agent_id.clone());
    new.schedule = Some(schedule("FREQ=DAILY;BYHOUR=9;BYMINUTE=0"));
    new.channel_id = Some(channel.id.clone());
    let automation = create(&setup, new).await;
    let host = Arc::new(FakeHost::new());
    let engine = engine(&setup, host.clone());

    // Make the channel write fail while the agent run itself succeeds.
    sqlx::query(
        "CREATE TRIGGER fail_delivery BEFORE INSERT ON messages
         BEGIN SELECT RAISE(ABORT, 'channel unavailable'); END",
    )
    .execute(setup.store.pool())
    .await
    .unwrap();
    assert_eq!(
        engine.tick(automation.next_run_at.unwrap()).await.unwrap(),
        1
    );
    assert_eq!(host.calls.load(Ordering::SeqCst), 1);
    let runs = setup
        .store
        .list_automation_runs(&automation.id, 10)
        .await
        .unwrap();
    assert_eq!(runs[0].outcome, AutomationRunOutcome::Ran);
    assert!(runs[0]
        .delivery_error
        .as_deref()
        .unwrap()
        .contains("channel unavailable"));
    assert!(runs[0].task_id.is_some());
    assert!(runs[0].delivered_message_id().is_none());
    // The real host stores the task output on the task when it completes;
    // the fake host only returns it, so record it for the retry to find.
    setup
        .store
        .update_task_status(
            runs[0].task_id.as_ref().unwrap(),
            &cowbot_core::task::TaskStatus::Completed {
                output: "Automation output".into(),
            },
        )
        .await
        .unwrap();

    // Restore the channel; a retry posts the stored output and does not call
    // the host again. The detail keeps the delivered message id.
    sqlx::query("DROP TRIGGER fail_delivery")
        .execute(setup.store.pool())
        .await
        .unwrap();
    let retried = engine
        .services()
        .retry_delivery(&automation.id, &runs[0].id)
        .await
        .unwrap();
    assert_eq!(retried.outcome, AutomationRunOutcome::Ran);
    assert!(retried.delivery_error.is_none());
    assert!(retried.delivered_message_id().is_some());
    assert_eq!(host.calls.load(Ordering::SeqCst), 1);
    let messages = setup.store.list_messages(&channel.id, 10).await.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].content, "Automation output");
}
