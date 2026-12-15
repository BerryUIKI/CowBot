//! The `ask_requester` tool: an agent parks its assignment on a question
//! (ADR-0086).
//!
//! A question travels in the `NeedsInput` event's `detail`, so the existing
//! `AssignmentUpdated` event and the background panel's assignment rows show it
//! without a new event kind or table. The answer comes back through
//! `AssignmentService::resume`, which takes it as the `Resumed` event's detail
//! and appends it to the resumed prompt.
//!
//! Who is asked is the assignment's `requester`: a delegated child's question
//! goes to the coordinator that delegated it, and a root's goes to the user.
//! That is the field the IM approval path already uses to decide who may act on
//! a card. A `System`-requested assignment has nobody to ask, and the scheduler
//! does not offer this tool for one rather than offering it and always
//! refusing.
//!
//! The tool ends the turn: the loop returns the question as its answer, and the
//! scheduler sees the assignment is already `NeedsInput` and settles nothing.

use async_trait::async_trait;
use cowbot_core::agent::AgentId;
use cowbot_core::assignment::{AssignmentId, AssignmentRequester};
use cowbot_core::error::CowError;
use cowbot_core::tool::{Tool, ToolCall, ToolResult};
use serde_json::json;

use crate::assignments::AssignmentService;

/// Tool name. It needs no grant: asking changes no workspace state.
pub const ASK_REQUESTER_TOOL_NAME: &str = "ask_requester";

/// The tool description shown to the model.
const ASK_REQUESTER_DESCRIPTION: &str = "Ask the person or agent who gave you this task one \
question and stop. The task is parked until they answer, and you are woken again with the answer \
as context; your next turn continues the same work. Use it when the answer changes what you would \
build, not for anything you could find out with your tools. Ask one specific question.";

/// An `ask_requester` call bound to one assignment.
pub struct AskRequesterTool {
    assignments: AssignmentService,
    assignment_id: AssignmentId,
    caller: AgentId,
    requester: AssignmentRequester,
}

impl AskRequesterTool {
    pub fn new(
        assignments: AssignmentService,
        assignment_id: AssignmentId,
        caller: AgentId,
        requester: AssignmentRequester,
    ) -> Self {
        Self {
            assignments,
            assignment_id,
            caller,
            requester,
        }
    }

    /// How the requester is named back to the model, so it knows who answers.
    fn requester_label(requester: &AssignmentRequester) -> &'static str {
        match requester {
            AssignmentRequester::User(_) => "the user",
            AssignmentRequester::Agent(_) => "the agent that delegated this task",
            AssignmentRequester::System => "nobody",
        }
    }
}

#[async_trait]
impl Tool for AskRequesterTool {
    fn name(&self) -> &str {
        ASK_REQUESTER_TOOL_NAME
    }

    fn description(&self) -> &str {
        ASK_REQUESTER_DESCRIPTION
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "question": {
                    "type": "string",
                    "description": "One specific question whose answer changes what you build."
                }
            },
            "required": ["question"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, call: &ToolCall) -> Result<ToolResult, CowError> {
        let Some(question) = call
            .arguments
            .get("question")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(ToolResult::failure(
                &call.id,
                "question is required and must be a non-empty string",
            ));
        };
        if self.requester == AssignmentRequester::System {
            return Ok(ToolResult::failure(
                &call.id,
                "no one can answer here; finish and report what you know",
            ));
        }

        // The question is the event's detail, and the label names who is being
        // asked. Both reach the desktop through the existing
        // `AssignmentUpdated` event, so a card shows the question without a new
        // event kind.
        let detail = format!("{} asks: {question}", self.caller.0);
        match self
            .assignments
            .needs_input(&self.assignment_id, Some(detail))
            .await
        {
            Ok(_) => Ok(ToolResult::success(
                &call.id,
                format!(
                    "Question sent to {}. Stop here: this task is parked until they answer, and \
                     you will be woken again with the answer.",
                    Self::requester_label(&self.requester)
                ),
            )),
            Err(error) => Ok(ToolResult::failure(&call.id, error.to_string())),
        }
    }
}
