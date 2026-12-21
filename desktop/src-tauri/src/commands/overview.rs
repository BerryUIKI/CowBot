//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

/// One summary entry per run group for sidebar cards and the background panel.
///
/// A server workspace has no worktrees on this machine, so the cards it shows
/// carry assignments only. The rest is computed the same way in both modes.
#[tauri::command]
pub async fn list_task_overview(state: Session) -> Result<Vec<TaskOverviewEntry>, String> {
    let tasks = state
        .client
        .list_tasks()
        .await
        .map_err(|error| error.to_string())?;
    let worktree_by_task: HashMap<String, TaskWorktree> = match state.local_client.as_deref() {
        Some(client) => client
            .list_worktrees()
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|worktree| (worktree.task_id.0.clone(), worktree))
            .collect(),
        None => HashMap::new(),
    };

    // A conversation's worktree is owned by a hidden task that never appears in
    // the task list; it still needs a sidebar card and its status comment.
    let mut conversation_worktrees: HashMap<String, (TaskWorktree, String)> = HashMap::new();
    if !worktree_by_task.is_empty() {
        if let Ok(summaries) = state.client.list_conversation_summaries().await {
            for summary in summaries {
                let Some(owner) = summary.settings.worktree_task_id.as_ref() else {
                    continue;
                };
                if let Some(worktree) = worktree_by_task.get(&owner.0) {
                    if worktree.status != WorktreeStatus::Removed {
                        conversation_worktrees.insert(
                            summary.channel.id.0.clone(),
                            (worktree.clone(), summary.channel.name.clone()),
                        );
                    }
                }
            }
        }
    }

    let mut groups: HashMap<String, Vec<Task>> = HashMap::new();
    for task in tasks {
        let run_id = task
            .run_group
            .as_ref()
            .map(|id| id.0.clone())
            .unwrap_or_else(|| task.id.0.clone());
        groups.entry(run_id).or_default().push(task);
    }

    let mut entries = Vec::new();
    for (run_id, group_tasks) in groups {
        let worktree = worktree_by_task.get(&run_id).cloned();
        let assignments = run_assignments(&state, &TaskId::new(run_id.clone())).await?;
        if assignments.is_empty() && worktree.is_none() {
            continue;
        }
        let Some(owner) = group_tasks.iter().find(|task| task.id.0 == run_id) else {
            continue;
        };
        if owner.archived || owner.source.is_turn() {
            continue;
        }

        let started_at = assignments
            .iter()
            .map(|assignment| assignment.created_at.to_rfc3339())
            .chain(
                worktree
                    .iter()
                    .map(|worktree| worktree.created_at.to_rfc3339()),
            )
            .min();
        let updated_at = assignments
            .iter()
            .map(|assignment| assignment.updated_at.to_rfc3339())
            .chain(
                worktree
                    .iter()
                    .map(|worktree| worktree.updated_at.to_rfc3339()),
            )
            .max();
        let (Some(started_at), Some(updated_at)) = (started_at, updated_at) else {
            continue;
        };

        let completed = assignments
            .iter()
            .filter(|assignment| assignment.status.is_terminal())
            .count() as u32;
        let total = assignments.len() as u32;
        let latest_tool_call = latest_run_tool_call(&state, &TaskId::new(run_id.clone())).await?;
        let title = if owner.title.trim().is_empty() {
            owner.description.clone()
        } else {
            owner.title.clone()
        };
        let channel_id = owner
            .channel_id
            .as_ref()
            .map(|channel| channel.0.clone())
            .or_else(|| {
                group_tasks
                    .iter()
                    .find_map(|task| task.channel_id.as_ref().map(|channel| channel.0.clone()))
            });

        let mut overview_assignments = Vec::with_capacity(assignments.len());
        for assignment in &assignments {
            let question = if assignment.status == AssignmentStatus::NeedsInput {
                state
                    .client
                    .list_assignment_events(&assignment.id)
                    .await
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .rev()
                    .find(|event| event.kind == AssignmentEventKind::NeedsInput)
                    .and_then(|event| event.detail)
            } else {
                None
            };
            overview_assignments.push(TaskOverviewAssignment {
                id: assignment.id.0.clone(),
                assignee: assignment.assignee.0.clone(),
                status: assignment.status,
                detail: overview_detail(assignment),
                question,
            });
        }

        entries.push(TaskOverviewEntry {
            run_id,
            title,
            channel_id,
            status: overview_status(&assignments).to_string(),
            progress: TaskOverviewProgress { completed, total },
            assignments: overview_assignments,
            worktree,
            latest_tool_call,
            started_at,
            updated_at,
        });
    }

    for (channel_id, (worktree, name)) in conversation_worktrees {
        let run_id = worktree.task_id.0.clone();
        let assignments = run_assignments(&state, &TaskId::new(run_id.clone())).await?;
        let completed = assignments
            .iter()
            .filter(|assignment| assignment.status.is_terminal())
            .count() as u32;
        let total = assignments.len() as u32;
        let started_at = worktree.created_at.to_rfc3339();
        let updated_at = worktree.updated_at.to_rfc3339();
        let mut overview_assignments = Vec::with_capacity(assignments.len());
        for assignment in &assignments {
            overview_assignments.push(TaskOverviewAssignment {
                id: assignment.id.0.clone(),
                assignee: assignment.assignee.0.clone(),
                status: assignment.status,
                detail: overview_detail(assignment),
                question: None,
            });
        }
        entries.push(TaskOverviewEntry {
            run_id,
            title: format!("Worktree · {name}"),
            channel_id: Some(channel_id.clone()),
            status: overview_status(&assignments).to_string(),
            progress: TaskOverviewProgress { completed, total },
            assignments: overview_assignments,
            worktree: Some(worktree),
            latest_tool_call: None,
            started_at,
            updated_at,
        });
    }

    entries.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    Ok(entries)
}
