//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

#[tauri::command]
pub async fn create_task(
    state: Session,
    description: String,
    expected_output: String,
    assignee: String,
    channel_id: Option<String>,
    approval_level: ApprovalLevel,
    worktree: Option<WorktreeSelection>,
) -> Result<Task, String> {
    // Resolve the project and branch before creating anything, so a bad
    // selection leaves no orphaned task behind.
    let requested_worktree = match &worktree {
        Some(selection) => {
            let config = load_config(&state)?;
            let project = config
                .project(&selection.project_id)
                .cloned()
                .ok_or_else(|| format!("project '{}' is not registered", selection.project_id))?;
            let branches = config::project_branches(&project.path)
                .map_err(|error| format!("project '{}' is not available: {error}", project.name))?;
            if selection.base_branch.trim().is_empty() {
                return Err("Choose a base branch for the worktree.".to_string());
            }
            if !branches
                .branches
                .iter()
                .any(|branch| branch == &selection.base_branch)
            {
                return Err(format!(
                    "base branch '{}' does not exist in '{}'. Available branches: {}",
                    selection.base_branch,
                    project.name,
                    branches.branches.join(", ")
                ));
            }
            Some((project, selection.base_branch.clone()))
        }
        None => None,
    };

    let mut task = NewTask::new(description, expected_output, AgentId::new(assignee));
    if let Some(channel_id) = channel_id {
        task = task.in_channel(ChannelId::new(channel_id));
    }
    task = task.with_approval_level(approval_level);

    let created = state
        .client
        .create_task(&task)
        .await
        .map_err(|error| error.to_string())?;

    if let Some((project, base_branch)) = requested_worktree {
        local(&state)?
            .request_worktree(&created.id, &project.id, &project.path, &base_branch)
            .await
            .map_err(|error| error.to_string())?;
    }

    Ok(created)
}

#[tauri::command]
pub async fn run_task(
    state: Session,
    task_id: String,
    approval_level: ApprovalLevel,
) -> Result<(), String> {
    let task = state
        .client
        .get_task(&TaskId::new(task_id.clone()))
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("task '{task_id}' was not found"))?;

    // Running a task needs this machine; check before preparing anything so a
    // server-mode call leaves no worktree behind.
    let Some(client) = state.local_client.clone() else {
        return Err(
            "running a task needs the local runtime and is not available in server mode"
                .to_string(),
        );
    };

    // A worktree task is prepared before spawning so a git failure rejects
    // the run and the task stays pending.
    let worktree = match local(&state)?
        .task_worktree(&task.id)
        .await
        .map_err(|error| error.to_string())?
    {
        Some(record) => match record.status {
            WorktreeStatus::Requested | WorktreeStatus::Ready => Some(
                local(&state)?
                    .prepare_worktree(&task.id)
                    .await
                    .map_err(|error| format!("The worktree could not be prepared: {error}"))?,
            ),
            WorktreeStatus::Removed => {
                return Err(
                    "This task's worktree was discarded. Create a new task to run in a worktree."
                        .to_string(),
                )
            }
            WorktreeStatus::Missing => {
                return Err(
                    "This task's worktree folder is missing. Discard the worktree and create a new task."
                        .to_string(),
                )
            }
        },
        None => None,
    };

    let running = state.running.clone();
    if !running.lock().insert(task_id.clone()) {
        return Err(format!("task '{task_id}' is already running"));
    }

    let (llm, model) = state.runtime_model();
    let tools = match &worktree {
        Some(record) => rooted_tools(
            Path::new(&record.worktree_path),
            state.config_path.clone(),
            state.client.clone(),
        ),
        None => state.tools.clone(),
    };
    let run_id = task_id.clone();
    let window = state.window().clone();
    let use_model_permissions = state.uses_remote_model();

    tauri::async_runtime::spawn(async move {
        let outcome: Result<(), String> = async {
            let mut options = cowbot_service::CrewRunOptions {
                approval_level,
                use_model_permissions,
                ..cowbot_service::CrewRunOptions::default()
            };
            // Plan runs and approved plans belong to the stored task: run it
            // with its own assignee so its plan, status, and history stay
            // attached to it. Other runs keep the standard crew pipeline.
            if approval_level == ApprovalLevel::PlanOnly || task.plan_approved {
                let agents = client
                    .list_agents()
                    .await
                    .map_err(|error| error.to_string())?;
                let assignee = task.assigned_agent.clone();
                let profile = agents
                    .into_iter()
                    .find(|agent| Some(&agent.id) == assignee.as_ref())
                    .ok_or_else(|| format!("task '{}' has no assignable agent", task.id))?;
                let agent = AgentInstance::new(profile, llm.clone(), tools.clone(), &model);
                if approval_level == ApprovalLevel::PlanOnly {
                    options.capture_plan_task = Some(task.id.clone());
                }
                client
                    .run_existing_task(&task, agent, options)
                    .await
                    .map_err(|error| error.to_string())?;
            } else {
                let mut crew = build_standard_crew(&task, worktree.as_ref(), &llm, &tools, &model);
                client
                    .run_crew_with_options(&mut crew, options)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        .await;

        running.lock().remove(&run_id);

        let payload = match outcome {
            Ok(()) => RunFinished {
                task_id: run_id,
                ok: true,
                error: None,
            },
            Err(error) => RunFinished {
                task_id: run_id,
                ok: false,
                error: Some(error),
            },
        };
        // The run settled in this window's profile, so only this window's
        // background cards change (ADR-0089).
        let _ = window.emit("cowbot-run-finished", payload);
    });

    Ok(())
}

/// Build the Planner/Coder/Reviewer pipeline used by the CLI, with the
/// submitted task's description as the objective.
///
/// Every crew task carries the submitted task's id as its run group, so the
/// run has one owning task for background cards and worktrees.
pub(crate) fn build_standard_crew(
    submitted: &Task,
    worktree: Option<&TaskWorktree>,
    llm: &std::sync::Arc<dyn cowbot_llm::LlmProvider>,
    tools: &cowbot_tools::ToolRegistry,
    model: &str,
) -> Crew {
    let objective = submitted.description.as_str();
    let run_group = submitted.id.clone();
    let checkout_note = worktree
        .map(|worktree| {
            format!(
                "\n\nRun in the git worktree at {} on branch {} (base branch {}). \
                 File and command tools are rooted there; do not modify the main checkout.",
                worktree.worktree_path, worktree.branch, worktree.base_branch
            )
        })
        .unwrap_or_default();
    let planner_profile = StandardRoles::planner();
    let planner_id = planner_profile.id.clone();
    let planner = AgentInstance::new(planner_profile, llm.clone(), tools.clone(), model);

    let coder_profile = StandardRoles::coder();
    let coder_id = coder_profile.id.clone();
    let coder = AgentInstance::new(coder_profile, llm.clone(), tools.clone(), model);

    let reviewer_profile = StandardRoles::reviewer();
    let reviewer_id = reviewer_profile.id.clone();
    let reviewer = AgentInstance::new(reviewer_profile, llm.clone(), tools.clone(), model);

    let mut crew = Crew::new();
    crew.add_agent(planner);
    crew.add_agent(coder);
    crew.add_agent(reviewer);

    let plan_task = Task::new(
        format!("Analyze objective and formulate architecture plan: {objective}{checkout_note}"),
        "A clear, step-by-step implementation and verification plan.",
    )
    .assign_to(planner_id)
    .in_run_group(run_group.clone());
    let plan_id = plan_task.id.clone();

    let code_task = Task::new(
        format!(
            "Execute code implementation and verify functionality in the sandbox.{checkout_note}"
        ),
        "Working source code and sandbox execution results.",
    )
    .assign_to(coder_id)
    .with_context_task(plan_id)
    .in_run_group(run_group.clone());

    let review_task = Task::new(
        format!(
            "Review implementation, tests, and diffs for correctness and edge cases.{checkout_note}"
        ),
        "Comprehensive review findings and final approval status.",
    )
    .assign_to(reviewer_id)
    .with_context_task(code_task.id.clone())
    .in_run_group(run_group);

    crew.add_task(plan_task);
    crew.add_task(code_task);
    crew.add_task(review_task);
    crew
}

#[tauri::command]
pub async fn list_tasks(state: Session) -> Result<Vec<Task>, String> {
    state
        .client
        .list_tasks()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn list_run_tasks(state: Session, task_id: String) -> Result<Vec<Task>, String> {
    state
        .client
        .list_run_tasks(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_task_worktree(
    state: Session,
    task_id: String,
) -> Result<Option<TaskWorktree>, String> {
    // A server workspace has no worktree on this machine. Reading one is a
    // detail refresh the task view always performs, so it answers "none"
    // rather than failing the whole panel.
    let Some(client) = state.local_client.as_deref() else {
        return Ok(None);
    };
    client
        .task_worktree(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn task_worktree_diff(
    state: Session,
    task_id: String,
) -> Result<TaskWorktreeDiff, String> {
    local(&state)?
        .worktree_diff(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn discard_task_worktree(
    state: Session,
    task_id: String,
) -> Result<TaskWorktree, String> {
    local(&state)?
        .discard_worktree(&TaskId::new(task_id))
        .await
        .map_err(|error| error.to_string())
}

/// Store a free-text checkpoint on a worktree record (ADR-0092).
#[tauri::command]
pub async fn set_task_worktree_status_comment(
    state: Session,
    task_id: String,
    comment: String,
) -> Result<TaskWorktree, String> {
    state
        .client
        .set_worktree_status_comment(&TaskId::new(task_id), &comment)
        .await
        .map_err(|error| error.to_string())
}

/// One run in the background overview.
#[derive(Debug, Clone, Serialize)]
pub struct TaskOverviewEntry {
    pub run_id: String,
    pub title: String,
    pub channel_id: Option<String>,
    pub status: String,
    pub progress: TaskOverviewProgress,
    pub assignments: Vec<TaskOverviewAssignment>,
    pub worktree: Option<TaskWorktree>,
    pub latest_tool_call: Option<ToolCallRecord>,
    pub started_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskOverviewProgress {
    pub completed: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskOverviewAssignment {
    pub id: String,
    pub assignee: String,
    pub status: AssignmentStatus,
    pub detail: Option<String>,
    /// The question a `needs_input` assignment is parked on (ADR-0086).
    ///
    /// Read from the last `needs_input` event, which is where the tool writes
    /// it, so the card can show what is being asked rather than only that
    /// something is.
    pub question: Option<String>,
}

/// One sidebar session's derived status plus its unread and mute state
/// (ADR-0093).
///
/// The status comes from the rows the desktop already has — pending approvals,
/// assignment states, and the newest message or settle — and the unread and
/// mute flags come from the device-local session state below.
#[derive(Debug, Clone, Serialize)]
pub struct SessionStatusView {
    pub channel_id: String,
    pub status: SessionStatus,
    pub unread: bool,
    pub muted: bool,
    /// The newest activity in the session, so the client can show "done" until
    /// the grace period ends and then fall back to "idle".
    pub updated_at: String,
}

/// The inputs for one channel's derived status.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChannelStatusInput {
    pub(crate) pending_approvals: u32,
    pub(crate) parked_assignments: u32,
    pub(crate) running_assignments: u32,
    pub(crate) queued_assignments: u32,
    pub(crate) failed_assignments: u32,
    pub(crate) completed_assignments: u32,
    pub(crate) last_activity: Option<DateTime<Utc>>,
    pub(crate) last_failed: bool,
}

impl ChannelStatusInput {
    pub(crate) fn status(&self, now: DateTime<Utc>) -> SessionStatus {
        derive_session_status(
            &SessionStatusInput {
                streaming: false,
                pending_approvals: self.pending_approvals,
                parked_assignments: self.parked_assignments,
                running_assignments: self.running_assignments,
                queued_assignments: self.queued_assignments,
                failed_assignments: self.failed_assignments,
                completed_assignments: self.completed_assignments,
                last_activity: self.last_activity,
                last_failed: self.last_failed,
            },
            now,
        )
    }
}

/// Fold a channel's tasks, assignments, approvals, and newest message into
/// the status input.
///
/// A task belongs to a session through `Task.channel_id`; a hidden worktree
/// owner is not a turn and carries no chat traffic, so it is left out. The
/// newest activity is the max of the message, assignment, and task times.
pub(crate) fn session_status_input(
    channel_id: &ChannelId,
    tasks: &[Task],
    assignments: &[Assignment],
    pending_approvals: &[Approval],
    newest_message: Option<&ChannelMessage>,
) -> ChannelStatusInput {
    let task_ids: std::collections::HashSet<&TaskId> = tasks
        .iter()
        .filter(|task| task.channel_id.as_ref() == Some(channel_id) && !task.source.is_turn())
        .map(|task| &task.id)
        .collect();
    let mut input = ChannelStatusInput::default();
    for task in tasks
        .iter()
        .filter(|task| task.channel_id.as_ref() == Some(channel_id) && !task.source.is_turn())
    {
        let mut task_activity: Option<DateTime<Utc>> = None;
        let mut task_failed = false;
        for assignment in assignments
            .iter()
            .filter(|assignment| assignment.task_id == task.id)
        {
            match assignment.status {
                AssignmentStatus::Queued => input.queued_assignments += 1,
                AssignmentStatus::Running | AssignmentStatus::Resume => {
                    input.running_assignments += 1
                }
                AssignmentStatus::Waiting | AssignmentStatus::NeedsInput => {
                    input.parked_assignments += 1
                }
                AssignmentStatus::Completed => input.completed_assignments += 1,
                AssignmentStatus::Failed | AssignmentStatus::Cancelled => {
                    input.failed_assignments += 1;
                    task_failed = true;
                }
            }
            if task_activity.is_none_or(|at| assignment.updated_at > at) {
                task_activity = Some(assignment.updated_at);
            }
        }
        if pending_approvals
            .iter()
            .any(|approval| task_ids.contains(&approval.task_id) && approval.task_id == task.id)
        {
            input.pending_approvals += 1;
        }
        if task_activity.is_some_and(|at| input.last_activity.is_none_or(|current| at > current)) {
            input.last_activity = task_activity;
            input.last_failed = task_failed;
        }
    }
    if let Some(message) = newest_message {
        if input.last_activity.is_none_or(|at| message.created_at > at) {
            input.last_activity = Some(message.created_at);
            input.last_failed = false;
        }
    }
    input
}

/// Where the device keeps per-session read markers and mutes (ADR-0093).
///
/// A JSON file beside `config.json`, keyed by workspace database, so the state
/// is local to this device and survives a restart without a migration. A
/// server workspace keys by its workspace id, so two servers do not share a
/// read marker.
pub(crate) fn session_state_path_from(config_path: &Path) -> PathBuf {
    config_path.with_file_name("session-state.json")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct SessionStateFile {
    /// `"<scope>/<channel_id>"` -> flags.
    #[serde(default)]
    sessions: HashMap<String, SessionFlags>,
}

pub(crate) fn session_scope(state: &WindowSession) -> String {
    format!("{}/{}", state.backend_scope(), state.active_database)
}

pub(crate) fn load_session_state(config_path: &Path) -> SessionStateFile {
    std::fs::read_to_string(session_state_path_from(config_path))
        .ok()
        .and_then(|contents| serde_json::from_str(&contents).ok())
        .unwrap_or_default()
}

pub(crate) fn save_session_state(
    config_path: &Path,
    file: &SessionStateFile,
) -> Result<(), String> {
    let path = session_state_path_from(config_path);
    let contents = serde_json::to_string_pretty(file)
        .map_err(|error| format!("failed to encode session state: {error}"))?;
    std::fs::write(&path, contents)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

pub(crate) fn session_flags(
    config_path: &Path,
    scope: &str,
    channel_id: &ChannelId,
) -> SessionFlags {
    let key = format!("{scope}/{}", channel_id.0);
    load_session_state(config_path)
        .sessions
        .get(&key)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn update_session_flags(
    config_path: &Path,
    scope: &str,
    channel_id: &ChannelId,
    update: impl FnOnce(&mut SessionFlags),
) -> Result<SessionFlags, String> {
    let key = format!("{scope}/{}", channel_id.0);
    let mut file = load_session_state(config_path);
    let entry = file.sessions.entry(key).or_default();
    entry.channel_id = channel_id.0.clone();
    update(entry);
    let saved = entry.clone();
    save_session_state(config_path, &file)?;
    Ok(saved)
}

/// The derived status, unread state, and mute of one sidebar session.
#[tauri::command]
pub async fn get_session_status(
    state: Session,
    channel_id: String,
) -> Result<SessionStatusView, String> {
    let channel_id = ChannelId::new(channel_id);
    let snapshot = status_snapshot(&state, std::slice::from_ref(&channel_id)).await?;
    snapshot
        .into_iter()
        .next()
        .ok_or_else(|| format!("session '{}' was not found", channel_id.0))
}

/// Derived status for every sidebar session at once, so a reload or a board
/// view has the whole picture in one read.
#[tauri::command]
pub async fn list_session_statuses(state: Session) -> Result<Vec<SessionStatusView>, String> {
    let channels = state
        .client
        .list_channels()
        .await
        .map_err(|error| error.to_string())?;
    let ids: Vec<ChannelId> = channels.into_iter().map(|channel| channel.id).collect();
    status_snapshot(&state, &ids).await
}

pub(crate) async fn status_snapshot(
    state: &WindowSession,
    channel_ids: &[ChannelId],
) -> Result<Vec<SessionStatusView>, String> {
    let tasks = state
        .client
        .list_tasks()
        .await
        .map_err(|error| error.to_string())?;
    let approvals = state
        .client
        .pending_approvals()
        .await
        .map_err(|error| error.to_string())?;
    let mut assignments = Vec::new();
    for task in &tasks {
        if task.channel_id.is_some() && !task.source.is_turn() {
            assignments.extend(
                state
                    .client
                    .list_assignments(&task.id)
                    .await
                    .map_err(|error| error.to_string())?,
            );
        }
    }
    let now = Utc::now();
    let scope = session_scope(state);
    let whole_workspace_muted = workspace_muted(&state.config_path, &scope);
    let mut views = Vec::with_capacity(channel_ids.len());
    for channel_id in channel_ids {
        let newest = state
            .client
            .list_messages(channel_id, 1)
            .await
            .ok()
            .and_then(|messages| messages.into_iter().last());
        let input = session_status_input(
            channel_id,
            &tasks,
            &assignments,
            &approvals,
            newest.as_ref(),
        );
        let flags = session_flags(&state.config_path, &scope, channel_id);
        let muted = whole_workspace_muted || flags.muted;
        let status = input.status(now);
        let unread = !muted
            && newest.as_ref().is_some_and(|message| {
                message_marks_unread(message) && flags.is_unread_at(message.created_at)
            });
        views.push(SessionStatusView {
            channel_id: channel_id.0.clone(),
            status,
            unread,
            muted,
            updated_at: input.last_activity.unwrap_or(now).to_rfc3339(),
        });
    }
    Ok(views)
}

/// Mark a session read now (when the user opens it).
#[tauri::command]
pub fn mark_session_read(state: Session, channel_id: String) -> Result<SessionFlags, String> {
    let channel_id = ChannelId::new(channel_id);
    let flags = update_session_flags(
        &state.config_path,
        &session_scope(&state),
        &channel_id,
        |flags| {
            flags.last_read_at = Some(Utc::now());
        },
    )?;
    let _ = state.window().emit(
        "cowbot-session-status",
        serde_json::json!({ "channel_id": channel_id.0, "unread": false }),
    );
    Ok(flags)
}

/// Mark a session unread again, so the bell shows it without a new reply.
#[tauri::command]
pub fn mark_session_unread(state: Session, channel_id: String) -> Result<SessionFlags, String> {
    let channel_id = ChannelId::new(channel_id);
    let scope = session_scope(&state);
    let flags = update_session_flags(&state.config_path, &scope, &channel_id, |flags| {
        flags.last_read_at = None;
    })?;
    let muted = channel_is_muted(&state.config_path, &scope, &channel_id);
    let _ = state.window().emit(
        "cowbot-session-status",
        serde_json::json!({ "channel_id": channel_id.0, "unread": !muted }),
    );
    Ok(flags)
}

/// Mute or unmute one session's unread bell and notifications (ADR-0093).
#[tauri::command]
pub fn set_session_muted(
    state: Session,
    channel_id: String,
    muted: bool,
) -> Result<SessionFlags, String> {
    let channel_id = ChannelId::new(channel_id);
    let flags = update_session_flags(
        &state.config_path,
        &session_scope(&state),
        &channel_id,
        |flags| {
            flags.muted = muted;
        },
    )?;
    let _ = state.window().emit(
        "cowbot-session-status",
        serde_json::json!({
            "channel_id": channel_id.0,
            "muted": muted,
            "unread": if muted { false } else { flags.last_read_at.is_none() },
        }),
    );
    Ok(flags)
}

/// Whether an entire workspace is muted for this device (ADR-0093).
///
/// A workspace mute is stored under a wildcard channel key in the same file,
/// so turning it on silences every session without changing their own flags.
pub(crate) fn workspace_muted(config_path: &Path, scope: &str) -> bool {
    session_flags(config_path, scope, &ChannelId::new("*")).muted
}

/// Whether a channel is muted for this device (ADR-0093), so the notifier can
/// skip it. The notifier knows the config path rather than a `WindowSession`,
/// so it reads the same file by path and scope.
pub fn channel_is_muted(config_path: &Path, scope: &str, channel_id: &ChannelId) -> bool {
    workspace_muted(config_path, scope) || session_flags(config_path, scope, channel_id).muted
}

/// Whether this device currently mutes the whole workspace (ADR-0093).
#[tauri::command]
pub fn get_workspace_muted(state: Session) -> Result<bool, String> {
    Ok(workspace_muted(&state.config_path, &session_scope(&state)))
}

/// Mute or unmute every session in this workspace (ADR-0093).
#[tauri::command]
pub fn set_workspace_muted(state: Session, muted: bool) -> Result<bool, String> {
    update_session_flags(
        &state.config_path,
        &session_scope(&state),
        &ChannelId::new("*"),
        |flags| {
            flags.muted = muted;
        },
    )?;
    let _ = state.window().emit(
        "cowbot-session-status",
        serde_json::json!({ "channel_id": "*", "muted": muted }),
    );
    Ok(muted)
}

/// Display status for a run, derived from its assignments.
pub(crate) fn overview_status(assignments: &[Assignment]) -> &'static str {
    use AssignmentStatus::*;
    if assignments.is_empty() {
        return "queued";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Running)
    {
        return "running";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == NeedsInput)
    {
        return "needs_input";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Waiting)
    {
        return "waiting";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Resume)
    {
        return "resume";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Queued)
    {
        return "queued";
    }
    if assignments
        .iter()
        .any(|assignment| assignment.status == Failed)
    {
        return "failed";
    }
    if assignments
        .iter()
        .all(|assignment| assignment.status == Cancelled)
    {
        return "cancelled";
    }
    "completed"
}

pub(crate) fn overview_detail(assignment: &Assignment) -> Option<String> {
    if let Some(error) = &assignment.last_error {
        return Some(error.clone());
    }
    match &assignment.outcome {
        Some(AssignmentOutcome::Completed { output }) => Some(output.clone()),
        Some(AssignmentOutcome::Failed { error }) => Some(error.clone()),
        Some(AssignmentOutcome::Cancelled { reason }) => Some(reason.clone()),
        None => None,
    }
}

/// Assignments of a run, including its crew tasks.
///
/// The local runtime answers from one query that follows `run_group`; a server
/// workspace combines its assignments route with the tasks it lists, so the
/// background panel shows the same groups in both modes.
pub(crate) async fn run_assignments(
    state: &WindowSession,
    run_id: &TaskId,
) -> Result<Vec<Assignment>, String> {
    if let Some(client) = state.local_client.as_deref() {
        return client
            .list_run_assignments(run_id)
            .await
            .map_err(|error| error.to_string());
    }
    let mut assignments = state
        .client
        .list_assignments(run_id)
        .await
        .map_err(|error| error.to_string())?;
    let tasks = state
        .client
        .list_tasks()
        .await
        .map_err(|error| error.to_string())?;
    for task in tasks
        .iter()
        .filter(|task| task.run_group.as_ref() == Some(run_id))
    {
        assignments.extend(
            state
                .client
                .list_assignments(&task.id)
                .await
                .map_err(|error| error.to_string())?,
        );
    }
    Ok(assignments)
}

/// The newest tool call in a run, from any task in its group.
pub(crate) async fn latest_run_tool_call(
    state: &WindowSession,
    run_id: &TaskId,
) -> Result<Option<ToolCallRecord>, String> {
    if let Some(client) = state.local_client.as_deref() {
        return client
            .latest_tool_call_for_task(run_id)
            .await
            .map_err(|error| error.to_string());
    }
    // A server route exists per run, so walk the group's runs and keep the
    // newest call.
    let mut members = vec![run_id.clone()];
    if let Ok(tasks) = state.client.list_tasks().await {
        members.extend(
            tasks
                .into_iter()
                .filter(|task| task.run_group.as_ref() == Some(run_id))
                .map(|task| task.id),
        );
    }
    let mut latest: Option<ToolCallRecord> = None;
    for member in members {
        for run in state
            .client
            .list_runs(&member)
            .await
            .map_err(|error| error.to_string())?
        {
            for call in state
                .client
                .list_tool_calls(&run.id)
                .await
                .map_err(|error| error.to_string())?
            {
                if latest
                    .as_ref()
                    .map(|current| call.created_at > current.created_at)
                    .unwrap_or(true)
                {
                    latest = Some(call);
                }
            }
        }
    }
    Ok(latest)
}
