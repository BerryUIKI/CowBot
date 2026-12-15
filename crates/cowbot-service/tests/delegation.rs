//! Delegation on the assignment tree (ADR-0086).
//!
//! A coordinator delegates, parks, and is woken with its child's output; a
//! child asks its requester a question, parks on `needs_input`, and continues
//! with the answer. Both flows are exercised through the real scheduler and the
//! real `delegate`/`ask_requester` tools, with a scripted model.

use std::sync::Arc;

use cowbot_agent::StandardRoles;
use cowbot_bus::EventBus;
use cowbot_core::agent::AgentId;
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::assignment::{
    AssignmentEventKind, AssignmentOrigin, AssignmentRequester, AssignmentStatus,
};
use cowbot_core::identity::WorkspaceId;
use cowbot_core::task::{Task, TaskSource, TaskStatus};
use cowbot_llm::{LlmToolCall, MockLlmProvider, MockTurn, StreamChunk};
use cowbot_service::{bootstrap_local, AssignmentScheduler, AssignmentService, CrewRunOptions};
use cowbot_store::Store;
use cowbot_tools::ToolRegistry;

async fn setup() -> (Store, WorkspaceId) {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    let context = bootstrap_local(&store).await.unwrap();
    (store, context.workspace.id)
}

fn options() -> CrewRunOptions {
    CrewRunOptions {
        approval_level: ApprovalLevel::Trusted,
        channel_id: None,
        max_concurrency: 2,
        use_model_permissions: false,
        capture_plan_task: None,
        approval_timeout: None,
    }
}

/// A turn that calls one tool and then stops.
fn tool_turn(id: &str, name: &str, arguments: serde_json::Value) -> MockTurn {
    MockTurn {
        chunks: vec![StreamChunk::ToolCall(LlmToolCall {
            id: id.to_string(),
            name: name.to_string(),
            arguments,
        })],
        finish_reason: Some("tool_calls".to_string()),
        chunk_delay: None,
        error_after_chunks: None,
    }
}

#[tokio::test]
async fn a_delegating_parent_parks_and_resumes_with_the_child_output() {
    let (store, workspace_id) = setup().await;
    let bus = EventBus::default_bus();
    let service = AssignmentService::new(store.clone(), bus.clone());

    // The coordinator both delegates and, on re-entry, answers. `allow_delegation`
    // is the grant, so no tool list has to name a tool that only exists inside
    // an execution.
    let planner = StandardRoles::planner();
    let planner_id = planner.id.clone();
    let reviewer = StandardRoles::reviewer();
    let reviewer_id = reviewer.id.clone();
    // A delegation resolves its assignee against the workspace's agents, so
    // both sides exist in the store, not just in the scheduler.
    store.upsert_agent(&workspace_id, &planner).await.unwrap();
    store.upsert_agent(&workspace_id, &reviewer).await.unwrap();

    // The planner is the only agent that calls `delegate`; the reviewer answers
    // in plain text.
    let planner_llm = Arc::new(MockLlmProvider::with_turns(vec![
        tool_turn(
            "call-1",
            "delegate",
            serde_json::json!({
                "description": "Check the migration for a lock",
                "expected_output": "A verdict",
                "assignee": "Cow-Reviewer"
            }),
        ),
        MockTurn::text("The reviewer will check it."),
        MockTurn::text("Done: the migration is safe."),
    ]));
    let reviewer_llm = Arc::new(MockLlmProvider::with_turns(vec![MockTurn::text(
        "Reviewed: no lock contention.",
    )]));

    let mut scheduler =
        AssignmentScheduler::new(store.clone(), bus.clone(), workspace_id.clone(), 2);
    scheduler.register_agent(planner, planner_llm, ToolRegistry::new(), "mock-model");
    scheduler.register_agent(reviewer, reviewer_llm, ToolRegistry::new(), "mock-model");

    let root_task =
        Task::new("Ship the migration", "A shipped migration").assign_to(planner_id.clone());
    let run_options = options();
    scheduler
        .enqueue(
            &root_task,
            AssignmentRequester::User("user-1".to_string()),
            AssignmentOrigin::User,
            &run_options,
        )
        .await
        .unwrap();

    let completed = scheduler.run_until_idle().await.unwrap();

    // The child is a real task the user can see, marked delegated rather than
    // as a turn.
    // A delegated task leaves `run_group` unset unless the parent had one, so
    // look it up by source instead.
    let delegated = store
        .list_tasks(&workspace_id)
        .await
        .unwrap()
        .into_iter()
        .filter(|task| task.source == TaskSource::Delegated)
        .collect::<Vec<_>>();
    assert_eq!(delegated.len(), 1, "all tasks: {delegated:#?}");
    let child_task = delegated.first().unwrap().clone();
    assert_eq!(child_task.assigned_agent, Some(reviewer_id.clone()));
    assert_eq!(
        child_task.status,
        TaskStatus::Completed {
            output: "Reviewed: no lock contention.".to_string()
        }
    );

    // The parent is one task, completed once, with the child's output in its
    // final answer.
    let parent = service
        .list_for_task(&root_task.id)
        .await
        .unwrap()
        .into_iter()
        .find(|assignment| assignment.parent_id.is_none())
        .unwrap();
    assert_eq!(parent.status, AssignmentStatus::Completed);
    assert_eq!(parent.executions, 2, "parking and resuming is two attempts");
    assert_eq!(parent.wakes, 1);
    assert_eq!(parent.depth, 0);

    let child = service
        .list_for_task(&child_task.id)
        .await
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(child.depth, 1);
    assert_eq!(child.parent_id, Some(parent.id.clone()));
    assert_eq!(child.root_id, parent.root_id);
    assert_eq!(
        child.requester,
        AssignmentRequester::Agent(planner_id.clone()),
        "a child's question goes back to the coordinator that delegated"
    );

    // The parked attempt ended its own turn and settled nothing: the run's
    // result map holds only what the parent settled with.
    let parent_output = completed
        .get(&root_task.id)
        .expect("the parent settles on its resumed attempt");
    assert!(
        parent_output.contains("Done: the migration is safe."),
        "{parent_output}"
    );
    assert!(
        !completed.contains_key(&child_task.id) || completed[&child_task.id] != *parent_output,
        "the child has its own result"
    );

    let events = service.events(&parent.id).await.unwrap();
    let kinds = events.iter().map(|event| event.kind).collect::<Vec<_>>();
    assert!(
        kinds.contains(&AssignmentEventKind::Waiting),
        "the delegating attempt parks: {kinds:?}"
    );
    assert!(
        kinds.contains(&AssignmentEventKind::Resumed),
        "the settled child wakes the parent: {kinds:?}"
    );
}

#[tokio::test]
async fn a_child_question_parks_and_resumes_with_the_answer() {
    let (store, workspace_id) = setup().await;
    let bus = EventBus::default_bus();
    let service = AssignmentService::new(store.clone(), bus.clone());

    let planner = StandardRoles::planner();
    let planner_id = planner.id.clone();
    let coder = StandardRoles::coder();
    store.upsert_agent(&workspace_id, &planner).await.unwrap();
    store.upsert_agent(&workspace_id, &coder).await.unwrap();

    // The planner delegates; the coder asks its requester a question and, on
    // re-entry, answers with the answer it was given.
    let planner_llm = Arc::new(MockLlmProvider::with_turns(vec![
        tool_turn(
            "call-1",
            "delegate",
            serde_json::json!({
                "description": "Write the exporter",
                "expected_output": "An exporter",
                "assignee": "Cow-Coder"
            }),
        ),
        MockTurn::text("The coder is on it."),
        MockTurn::text("Exporter written."),
    ]));
    let coder_llm = Arc::new(MockLlmProvider::with_turns(vec![
        tool_turn(
            "call-coder-1",
            "ask_requester",
            serde_json::json!({"question": "CSV or JSON?"}),
        ),
        MockTurn::text("JSON it is."),
    ]));

    let mut scheduler =
        AssignmentScheduler::new(store.clone(), bus.clone(), workspace_id.clone(), 2);
    scheduler.register_agent(planner, planner_llm, ToolRegistry::new(), "mock-model");
    scheduler.register_agent(coder, coder_llm, ToolRegistry::new(), "mock-model");

    let root_task = Task::new("Export the report", "An export").assign_to(planner_id.clone());
    let run_options = options();
    scheduler
        .enqueue(
            &root_task,
            AssignmentRequester::User("user-1".to_string()),
            AssignmentOrigin::User,
            &run_options,
        )
        .await
        .unwrap();

    // The first pass parks the child on its question. The parent is waiting on
    // it, so the scheduler goes idle with two assignments parked and nothing
    // settled.
    let first = scheduler.run_until_idle().await.unwrap();
    assert!(!first.contains_key(&root_task.id), "first={first:?}");
    let child_before_answer = store
        .list_tasks(&workspace_id)
        .await
        .unwrap()
        .into_iter()
        .find(|task| task.source == TaskSource::Delegated)
        .expect("the delegation created a child task");
    let child_assignment = service
        .list_for_task(&child_before_answer.id)
        .await
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(child_assignment.status, AssignmentStatus::NeedsInput);
    assert!(
        !first.contains_key(&root_task.id),
        "a parked coordinator has not settled"
    );

    let delegated = store
        .list_tasks(&workspace_id)
        .await
        .unwrap()
        .into_iter()
        .find(|task| task.source == TaskSource::Delegated)
        .expect("the delegation created a child task");
    let child = service
        .list_for_task(&delegated.id)
        .await
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(
        child.status,
        AssignmentStatus::NeedsInput,
        "ask_requester parks the child"
    );
    let events = service.events(&child.id).await.unwrap();
    let question = events
        .iter()
        .find(|event| event.kind == AssignmentEventKind::NeedsInput)
        .and_then(|event| event.detail.clone())
        .expect("the question travels in the event detail");
    assert!(question.contains("CSV or JSON?"), "{question}");

    // The coordinator answers. This is what the client surface calls.
    service
        .resume(&child.id, Some("JSON.".to_string()))
        .await
        .unwrap();
    let settled = scheduler.run_until_idle().await.unwrap();
    assert!(
        settled.contains_key(&delegated.id),
        "the answered child settles: {settled:?}"
    );
    assert!(
        settled.contains_key(&root_task.id),
        "and the coordinator settles after it"
    );

    let answered = service
        .list_for_task(&delegated.id)
        .await
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(answered.status, AssignmentStatus::Completed);
    assert_eq!(answered.executions, 2);
}

#[tokio::test]
async fn a_delegation_that_exceeds_the_depth_limit_fails_the_tool_call_only() {
    let (store, workspace_id) = setup().await;
    let bus = EventBus::default_bus();

    // An agent that ignores its tools' refusals and keeps going: the second
    // turn finishes the task after the refused delegation, which is what the
    // ADR asks of a model that hits a rail.
    let planner = StandardRoles::planner();
    let planner_id = planner.id.clone();
    let llm = Arc::new(MockLlmProvider::with_turns(vec![
        tool_turn(
            "call-1",
            "delegate",
            serde_json::json!({
                "description": "Everything at once",
                "expected_output": "Everything",
                "assignee": "Nobody at all"
            }),
        ),
        MockTurn::text("No one matched, so I did it myself."),
    ]));

    let mut scheduler = AssignmentScheduler::new(store.clone(), bus, workspace_id.clone(), 1);
    scheduler.register_agent(planner, llm, ToolRegistry::new(), "mock-model");

    let root_task = Task::new("Try a delegation", "A result").assign_to(planner_id);
    let run_options = options();
    scheduler
        .enqueue(
            &root_task,
            AssignmentRequester::User("user-1".to_string()),
            AssignmentOrigin::User,
            &run_options,
        )
        .await
        .unwrap();

    let completed = scheduler.run_until_idle().await.unwrap();
    assert_eq!(
        completed.get(&root_task.id).map(String::as_str),
        Some("No one matched, so I did it myself."),
        "a refused delegation is a failed tool result, not a failed assignment"
    );

    // A refused call writes no task.
    let delegated = store
        .list_tasks(&workspace_id)
        .await
        .unwrap()
        .into_iter()
        .filter(|task| task.source == TaskSource::Delegated)
        .count();
    assert_eq!(delegated, 0);
}

#[tokio::test]
async fn an_agent_without_delegation_is_never_offered_the_tool() {
    let (store, workspace_id) = setup().await;
    let bus = EventBus::default_bus();

    // The coder's profile does not allow delegation, so the model sees no such
    // tool and its scripted call fails as an unknown tool.
    let coder = StandardRoles::coder();
    assert!(!coder.allow_delegation, "the standard coder has no grant");
    let coder_id = coder.id.clone();
    let llm = Arc::new(MockLlmProvider::with_turns(vec![
        tool_turn(
            "call-1",
            "delegate",
            serde_json::json!({
                "description": "Hand it off",
                "expected_output": "Something",
                "assignee": "Cow-Planner"
            }),
        ),
        MockTurn::text("I did it myself."),
    ]));

    let mut scheduler = AssignmentScheduler::new(store.clone(), bus, workspace_id.clone(), 1);
    scheduler.register_agent(coder, llm, ToolRegistry::new(), "mock-model");

    let task = Task::new("Write it", "Code").assign_to(coder_id);
    let run_options = options();
    scheduler
        .enqueue(
            &task,
            AssignmentRequester::User("user-1".to_string()),
            AssignmentOrigin::User,
            &run_options,
        )
        .await
        .unwrap();

    let completed = scheduler.run_until_idle().await.unwrap();
    assert_eq!(
        completed.get(&task.id).map(String::as_str),
        Some("I did it myself."),
        "an unknown tool fails the call, not the assignment"
    );
    let delegated = store
        .list_tasks(&workspace_id)
        .await
        .unwrap()
        .into_iter()
        .filter(|source| source.source == TaskSource::Delegated)
        .count();
    assert_eq!(delegated, 0);
}

#[tokio::test]
async fn a_stale_attempt_cannot_settle_the_assignment_that_replaced_it() {
    let (store, workspace_id) = setup().await;
    let service = AssignmentService::new(store.clone(), EventBus::default_bus());
    let agent: AgentId = AgentId::new("agent-1");
    let task = Task::new("Work", "Output").assign_to(agent.clone());
    store.create_task(&workspace_id, None, &task).await.unwrap();
    let assignment = service
        .enqueue_root(
            &task,
            AssignmentOrigin::User,
            AssignmentRequester::User("user-1".to_string()),
            agent,
            ApprovalLevel::Ask,
        )
        .await
        .unwrap();

    // Attempt 1 parks on a child, attempt 2 resumes and runs.
    service.start(&assignment.id).await.unwrap();
    service.mark_waiting(&assignment.id).await.unwrap();
    service.resume(&assignment.id, None).await.unwrap();
    service.start(&assignment.id).await.unwrap();

    let stale = service.complete(&assignment.id, 1, "from attempt 1").await;
    assert!(
        stale.is_err(),
        "a receipt from an earlier attempt must be refused"
    );
    let current = service
        .complete(&assignment.id, 2, "from attempt 2")
        .await
        .unwrap();
    assert_eq!(
        current.outcome,
        Some(cowbot_core::assignment::AssignmentOutcome::Completed {
            output: "from attempt 2".to_string()
        })
    );
}

#[tokio::test]
async fn resume_accepts_a_waiting_or_asked_assignment_only() {
    let (store, workspace_id) = setup().await;
    let service = AssignmentService::new(store.clone(), EventBus::default_bus());
    let agent: AgentId = AgentId::new("agent-1");
    let task = Task::new("Work", "Output").assign_to(agent.clone());
    store.create_task(&workspace_id, None, &task).await.unwrap();
    let assignment = service
        .enqueue_root(
            &task,
            AssignmentOrigin::User,
            AssignmentRequester::User("user-1".to_string()),
            agent,
            ApprovalLevel::Ask,
        )
        .await
        .unwrap();

    // Queued is not a parked state: only a wake may resume it.
    assert!(service.resume(&assignment.id, None).await.is_err());
    service.start(&assignment.id).await.unwrap();
    // NeedsInput is the second parked state (ADR-0086).
    service
        .needs_input(&assignment.id, Some("Which format?".to_string()))
        .await
        .unwrap();
    let resumed = service
        .resume(&assignment.id, Some("JSON.".to_string()))
        .await
        .unwrap();
    assert_eq!(resumed.status, AssignmentStatus::Resume);

    let events = service.events(&assignment.id).await.unwrap();
    let answered = events
        .iter()
        .find(|event| event.kind == AssignmentEventKind::Resumed)
        .expect("the resume is recorded");
    assert_eq!(answered.detail.as_deref(), Some("JSON."));
}
