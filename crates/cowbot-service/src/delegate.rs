//! The `delegate` tool: an agent hands part of its work to another agent
//! (ADR-0086).
//!
//! The tool is bound to the assignment that runs it, so the model names an
//! assignee and never a parent. The scheduler registers it per assignment for
//! agents whose profile both lists [`DELEGATE_TOOL_NAME`] and sets
//! `allow_delegation`, which keeps the normal tool-selection model.
//!
//! Its refusals — a terminal parent, the depth limit, an exhausted request
//! budget, a delegation back to an ancestor — come back as **failed tool
//! results**, not errors that end the loop. An agent that hits the depth limit
//! should finish the work itself and say so, not fail the whole assignment.
//! That is the same rule ADR-0072 applies to capabilities.
//!
//! The child copies the parent's channel and run group. The channel is what
//! attributes the child's usage rows and memory recall to the room the work was
//! asked in, and it is what decides whether the resumed execution publishes a
//! `Conversation` turn instead of a `Task` turn — without it, a delegation
//! inside a channel would stream into a task no chat has open.

use async_trait::async_trait;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::assignment::{AssignmentId, AssignmentRequester};
use cowbot_core::channel::ChannelId;
use cowbot_core::error::CowError;
use cowbot_core::identity::WorkspaceId;
use cowbot_core::task::{Task, TaskId, TaskSource};
use cowbot_core::tool::{Tool, ToolCall, ToolResult};
use serde_json::json;

use crate::assignments::AssignmentService;

/// Name an agent profile lists to receive the tool. `allow_delegation` has to
/// be set as well.
pub const DELEGATE_TOOL_NAME: &str = "delegate";

/// The tool description shown to the model.
const DELEGATE_DESCRIPTION: &str = "Hand one piece of this task to another agent. The work runs \
as a child of this task; you are woken again with its result when it settles, so end your answer \
after delegating and say what you handed off. Name the assignee by name, as listed in the \
workspace. The child inherits this task's channel and approval level, and it cannot ask for a \
higher one. Delegation is refused past the depth limit or when the budget is spent, and the \
refusal arrives as a failed tool result: finish the work yourself and report that you did.";

/// A `delegate` call bound to one assignment.
pub struct DelegateTool {
    assignments: AssignmentService,
    workspace_id: WorkspaceId,
    parent_id: AssignmentId,
    caller: AgentId,
    approval_level: ApprovalLevel,
    channel_id: Option<ChannelId>,
    run_group: Option<TaskId>,
}

impl DelegateTool {
    pub fn new(
        assignments: AssignmentService,
        workspace_id: WorkspaceId,
        parent_id: AssignmentId,
        caller: AgentId,
        approval_level: ApprovalLevel,
        channel_id: Option<ChannelId>,
        run_group: Option<TaskId>,
    ) -> Self {
        Self {
            assignments,
            workspace_id,
            parent_id,
            caller,
            approval_level,
            channel_id,
            run_group,
        }
    }

    /// Resolve an assignee by agent name or id, refusing this agent itself.
    fn resolve_assignee<'a>(
        agents: &'a [AgentProfile],
        wanted: &str,
        caller: &AgentId,
    ) -> Result<&'a AgentProfile, String> {
        let Some(agent) = agents.iter().find(|agent| {
            agent.name.eq_ignore_ascii_case(wanted) || agent.id.0.eq_ignore_ascii_case(wanted)
        }) else {
            return Err(format!(
                "No agent matches '{wanted}'. Available agents: {}",
                agents
                    .iter()
                    .filter(|agent| &agent.id != caller)
                    .map(|agent| agent.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        };
        if &agent.id == caller {
            return Err(
                "Delegating to yourself would just be another turn of this task; do the work here \
                 or name a different agent."
                    .to_string(),
            );
        }
        Ok(agent)
    }
}

#[async_trait]
impl Tool for DelegateTool {
    fn name(&self) -> &str {
        DELEGATE_TOOL_NAME
    }

    fn description(&self) -> &str {
        DELEGATE_DESCRIPTION
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "description": {
                    "type": "string",
                    "description": "What the other agent must do, as a self-contained instruction."
                },
                "expected_output": {
                    "type": "string",
                    "description": "The deliverable the other agent must produce."
                },
                "assignee": {
                    "type": "string",
                    "description": "Agent name or id."
                }
            },
            "required": ["description", "expected_output", "assignee"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, call: &ToolCall) -> Result<ToolResult, CowError> {
        let Some(description) = call
            .arguments
            .get("description")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(ToolResult::failure(
                &call.id,
                "description is required and must be a non-empty string",
            ));
        };
        let Some(expected_output) = call
            .arguments
            .get("expected_output")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(ToolResult::failure(
                &call.id,
                "expected_output is required and must be a non-empty string",
            ));
        };
        let Some(assignee) = call
            .arguments
            .get("assignee")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(ToolResult::failure(
                &call.id,
                "assignee is required and must be a non-empty string",
            ));
        };

        let agents = self
            .assignments
            .store()
            .list_agents(&self.workspace_id)
            .await?;
        let target = match Self::resolve_assignee(&agents, assignee, &self.caller) {
            Ok(agent) => agent.clone(),
            Err(reason) => return Ok(ToolResult::failure(&call.id, reason)),
        };

        let mut task = Task::new(description, expected_output)
            .assign_to(target.id.clone())
            .from_source(TaskSource::Delegated);
        if let Some(channel_id) = &self.channel_id {
            task = task.in_channel(channel_id.clone());
        }
        if let Some(run_group) = &self.run_group {
            task = task.in_run_group(run_group.clone());
        }
        // Every refusal is decided before the task is written: there is no task
        // deletion in the store, so a rail checked afterwards would leave a row
        // nothing will ever run (ADR-0086).
        let requester = AssignmentRequester::Agent(self.caller.clone());
        if let Err(refusal) = self
            .assignments
            .check_delegation(&self.parent_id, &target.id)
            .await
        {
            return Ok(ToolResult::failure(&call.id, refusal.to_string()));
        }
        self.assignments
            .store()
            .create_task(&self.workspace_id, task.channel_id.as_ref(), &task)
            .await?;

        // The child's requester is the agent that delegated, so its questions
        // and approval cards come back to its coordinator rather than to the
        // user. The parent's own requester is deliberately not inherited: the
        // parent may itself have been delegated to.
        match self
            .assignments
            .delegate(
                &self.parent_id,
                &task,
                requester,
                target.id.clone(),
                self.approval_level,
            )
            .await
        {
            Ok(child) => Ok(ToolResult::success(
                &call.id,
                format!(
                    "Delegated to {} as task {}. Stop here and say what you handed off; you will \
                     be woken with its result when it settles. Child assignment {}, depth {}.",
                    target.name, task.id.0, child.id.0, child.depth
                ),
            )),
            Err(error) => Ok(ToolResult::failure(&call.id, error.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str) -> AgentProfile {
        AgentProfile::new(name, "Role", "Goal", "Backstory")
    }

    #[test]
    fn an_assignee_is_resolved_by_name_or_id_and_never_the_caller() {
        let coder = agent("Cow-Coder");
        let coder_id = coder.id.clone();
        let reviewer = agent("Cow-Reviewer");
        let agents = vec![coder, reviewer.clone()];

        let by_name = DelegateTool::resolve_assignee(&agents, "cow-reviewer", &coder_id).unwrap();
        assert_eq!(by_name.id, reviewer.id);
        let by_id = DelegateTool::resolve_assignee(&agents, &reviewer.id.0, &coder_id).unwrap();
        assert_eq!(by_id.id, reviewer.id);
    }

    #[test]
    fn delegating_to_yourself_is_refused_with_a_reason() {
        let coder = agent("Cow-Coder");
        let coder_id = coder.id.clone();
        let agents = vec![coder];

        let refused = DelegateTool::resolve_assignee(&agents, "Cow-Coder", &coder_id).unwrap_err();
        assert!(refused.contains("another turn of this task"), "{refused}");
    }

    #[test]
    fn an_unknown_assignee_lists_every_other_agent() {
        let coder = agent("Cow-Coder");
        let reviewer = agent("Cow-Reviewer");
        let coder_id = coder.id.clone();
        let agents = vec![coder, reviewer];

        let refused = DelegateTool::resolve_assignee(&agents, "Nobody", &coder_id).unwrap_err();
        assert!(refused.contains("Cow-Reviewer"), "{refused}");
        assert!(!refused.contains("Cow-Coder,"), "{refused}");
    }
}
