use crate::agent::AgentId;
use crate::channel::ChannelId;
use crate::identity::UserId;
use crate::integration::IntegrationKind;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Unique identifier for a task.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskId(pub String);

impl TaskId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn random() -> Self {
        Self(Uuid::new_v4().to_string())
    }
}

impl std::fmt::Display for TaskId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Status of a task in the platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    InProgress,
    Completed { output: String },
    Failed { error: String },
    Cancelled,
}

impl TaskStatus {
    /// Whether the task can no longer change without a new execution.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Completed { .. } | Self::Failed { .. } | Self::Cancelled
        )
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Where a task came from.
///
/// Conversation turns reuse the task pipeline but are not work items, so the
/// desktop can list user-created tasks without the turns that produced them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskSource {
    /// A work item the user created.
    #[default]
    User,
    /// A reply in a channel or an agent direct conversation.
    ChannelTurn,
    /// A reply in a user-created conversation session.
    ConversationTurn,
    /// The approval anchor of a `/btw` side question.
    ///
    /// A side question is not a turn and never runs as an assignment, but an
    /// approval row needs a task to hang from (ADR-0070). This row exists only
    /// to be that anchor: it is never scheduled, never completed, and the
    /// desktop hides it with the other turn sources.
    SideQuestion,
    /// Work one agent delegated to another on the assignment tree
    /// (ADR-0086).
    ///
    /// This is real work the user asked for, one step removed, so it is shown
    /// with the user's own work rather than hidden with the turns.
    Delegated,
    /// Work an automation started on a schedule or a connector event
    /// (ADR-0090).
    ///
    /// Visible as work, not a turn: a scheduled run is a task the user can
    /// open, inspect, and cancel.
    Automation,
    /// The owning row of a conversation's shared worktree (ADR-0092).
    ///
    /// It carries the worktree record and never runs; like a turn it is
    /// hidden from the task list.
    ConversationWorktree,
}

impl TaskSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::ChannelTurn => "channel_turn",
            Self::ConversationTurn => "conversation_turn",
            Self::SideQuestion => "side_question",
            Self::Delegated => "delegated",
            Self::Automation => "automation",
            Self::ConversationWorktree => "conversation_worktree",
        }
    }

    /// Whether this row is a turn rather than a work item.
    ///
    /// The desktop hides these from the task list by default; a side question
    /// belongs to that group because it is a question asked in passing, not
    /// work to run. This is a positive list on purpose (ADR-0086): a new work
    /// source is visible unless it says otherwise, and a new turn source is
    /// expected to say so.
    pub fn is_turn(self) -> bool {
        matches!(
            self,
            Self::ChannelTurn
                | Self::ConversationTurn
                | Self::SideQuestion
                | Self::ConversationWorktree
        )
    }
}

/// Who asked for an action through an IM connector, when it was not the
/// workspace owner (ADR-0091).
///
/// Carried on the task so task detail, audit rows, and approval cards can say
/// `asked by <name> via <connector>` instead of showing only a bridge user id.
#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskerAttribution {
    /// The name the platform showed for the account, clipped when rendered.
    pub name: String,
    /// The platform the request came from.
    pub platform: IntegrationKind,
    /// The CowBot bridge user the platform account speaks as.
    pub user_id: UserId,
}

impl AskerAttribution {
    /// Longest display name kept in the attribution line.
    pub const MAX_NAME_CHARS: usize = 140;

    /// The attribution line, `asked by <name> via <connector>`.
    pub fn line(&self) -> String {
        format!(
            "asked by {} via {}",
            clip_name(&self.name),
            self.platform.display_name()
        )
    }
}

/// Clip an asker name on a character boundary for a single-line attribution.
fn clip_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.chars().count() <= AskerAttribution::MAX_NAME_CHARS {
        return trimmed.to_string();
    }
    let mut clipped: String = trimmed
        .chars()
        .take(AskerAttribution::MAX_NAME_CHARS)
        .collect();
    clipped.push('…');
    clipped
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Task abstraction inspired by CrewAI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    /// Unique task ID
    pub id: TaskId,
    /// Short title shown in lists and headings
    #[serde(default)]
    pub title: String,
    /// Detailed description of what must be executed
    pub description: String,
    /// Clear definition of the expected deliverable
    pub expected_output: String,
    /// Agent assigned to execute this task
    pub assigned_agent: Option<AgentId>,
    /// Channel the task was created in, when it has one. Used to attribute LLM
    /// usage to the conversation that caused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<ChannelId>,
    /// Prerequisite task IDs whose outputs will be injected as context
    pub context_tasks: Vec<TaskId>,
    /// Task that started the run this task belongs to.
    ///
    /// A crew run sets this to the submitted task's id on every task it
    /// creates, so cards and worktrees have one owning task. Manual tasks and
    /// channel turns leave it unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_group: Option<TaskId>,
    /// Where this task came from: a user-created work item or a conversation
    /// turn that reused the task pipeline.
    #[serde(default)]
    pub source: TaskSource,
    /// Current execution status
    pub status: TaskStatus,
    /// Whether the task was archived by the user
    #[serde(default)]
    pub archived: bool,
    /// Plan artifact produced by a Plan-mode run, stored with the task until
    /// the user approves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Whether the stored plan was approved to continue in Manual mode.
    #[serde(default)]
    pub plan_approved: bool,
    /// Who asked for this work through an IM connector, when that was not the
    /// workspace owner (ADR-0091). `None` for every other task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_by: Option<AskerAttribution>,
}

impl Task {
    pub fn new(description: impl Into<String>, expected_output: impl Into<String>) -> Self {
        let description = description.into();
        Self {
            id: TaskId::random(),
            title: title_from_description(&description),
            description,
            expected_output: expected_output.into(),
            assigned_agent: None,
            channel_id: None,
            context_tasks: Vec::new(),
            run_group: None,
            source: TaskSource::User,
            status: TaskStatus::Pending,
            archived: false,
            plan: None,
            plan_approved: false,
            asked_by: None,
        }
    }

    pub fn with_channel(mut self, channel_id: ChannelId) -> Self {
        self.channel_id = Some(channel_id);
        self
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        let title = title.into().trim().to_string();
        if !title.is_empty() {
            self.title = truncate_title(&title);
        }
        self
    }

    pub fn assign_to(mut self, agent_id: AgentId) -> Self {
        self.assigned_agent = Some(agent_id);
        self
    }

    pub fn in_channel(mut self, channel_id: ChannelId) -> Self {
        self.channel_id = Some(channel_id);
        self
    }

    pub fn with_context_task(mut self, task_id: TaskId) -> Self {
        self.context_tasks.push(task_id);
        self
    }

    /// Attach this task to the run started by `task_id`.
    pub fn in_run_group(mut self, task_id: TaskId) -> Self {
        self.run_group = Some(task_id);
        self
    }

    /// Mark the task as a conversation turn instead of a user-created work item.
    pub fn from_source(mut self, source: TaskSource) -> Self {
        self.source = source;
        self
    }

    /// Record who asked for this work through a connector (ADR-0091).
    pub fn with_asked_by(mut self, attribution: AskerAttribution) -> Self {
        self.asked_by = Some(attribution);
        self
    }
}

fn title_from_description(description: &str) -> String {
    let line = description
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    truncate_title(line)
}

/// The user message an agent receives for one task execution.
///
/// The agent runtime and the context preview both use this function, so what an
/// inspector shows stays identical to what the model was sent.
pub fn task_execution_prompt(task: &Task, context_outputs: &[String]) -> String {
    let mut prompt = format!(
        "Task Description:\n{}\n\nExpected Output Format:\n{}",
        task.description, task.expected_output
    );
    if !context_outputs.is_empty() {
        prompt.push_str("\n\nPrerequisite Context from Prior Tasks:\n");
        for (index, output) in context_outputs.iter().enumerate() {
            prompt.push_str(&format!("{}. {}\n", index + 1, output));
        }
    }
    prompt
}

fn truncate_title(title: &str) -> String {
    const MAX_CHARS: usize = 80;
    let mut chars = title.chars();
    let mut truncated: String = chars.by_ref().take(MAX_CHARS).collect();
    if chars.next().is_some() {
        truncated.push('…');
    }
    if truncated.is_empty() {
        "Task".to_string()
    } else {
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_titles_use_the_first_non_empty_line() {
        let task = Task::new("\n  First line  \nSecond line", "Output");
        assert_eq!(task.title, "First line");
    }

    #[test]
    fn task_execution_prompt_appends_prerequisite_outputs() {
        let task = Task::new("Build the thing", "A diff");
        assert_eq!(
            task_execution_prompt(&task, &[]),
            "Task Description:\nBuild the thing\n\nExpected Output Format:\nA diff"
        );
        assert_eq!(
            task_execution_prompt(&task, &["first result".to_string(), "second".to_string()]),
            "Task Description:\nBuild the thing\n\nExpected Output Format:\nA diff\n\n\
             Prerequisite Context from Prior Tasks:\n1. first result\n2. second\n"
        );
    }

    #[test]
    fn task_titles_truncate_long_descriptions() {
        let description = "x".repeat(100);
        let task = Task::new(description, "Output");
        assert_eq!(task.title.chars().count(), 81);
        assert!(task.title.ends_with('…'));
    }

    #[test]
    fn explicit_titles_are_trimmed_and_fall_back_when_empty() {
        let task = Task::new("Description", "Output").with_title("  Short title  ");
        assert_eq!(task.title, "Short title");

        let task = Task::new("Description", "Output").with_title("   ");
        assert_eq!(task.title, "Description");
    }

    #[test]
    fn terminal_statuses_are_recognized() {
        assert!(!TaskStatus::Pending.is_terminal());
        assert!(!TaskStatus::InProgress.is_terminal());
        assert!(TaskStatus::Cancelled.is_terminal());
        assert!(TaskStatus::Completed {
            output: "done".to_string()
        }
        .is_terminal());
        assert!(TaskStatus::Failed {
            error: "failed".to_string()
        }
        .is_terminal());
    }

    #[test]
    fn run_groups_are_optional_and_serialize_cleanly() {
        let owner = TaskId::new("owner");
        let task = Task::new("Child", "Output").in_run_group(owner.clone());
        assert_eq!(task.run_group, Some(owner));

        let value = serde_json::to_value(&task).unwrap();
        assert_eq!(value["run_group"], "owner");

        let legacy: Task = serde_json::from_value(serde_json::json!({
            "id": "legacy",
            "description": "Old task",
            "expected_output": "Output",
            "assigned_agent": null,
            "context_tasks": [],
            "status": "pending",
        }))
        .unwrap();
        assert!(legacy.run_group.is_none());
        assert!(!serde_json::to_value(&legacy)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("run_group"));
    }

    #[test]
    fn task_source_defaults_to_user_and_round_trips() {
        let task = Task::new("Work", "Output");
        assert_eq!(task.source, TaskSource::User);
        assert_eq!(task.source.as_str(), "user");

        let turn = Task::new("Reply", "Output").from_source(TaskSource::ChannelTurn);
        assert_eq!(turn.source.as_str(), "channel_turn");
        let value = serde_json::to_value(&turn).unwrap();
        assert_eq!(value["source"], "channel_turn");

        let legacy: Task = serde_json::from_value(serde_json::json!({
            "id": "legacy",
            "description": "Old task",
            "expected_output": "Output",
            "assigned_agent": null,
            "context_tasks": [],
            "status": "pending",
        }))
        .unwrap();
        assert_eq!(legacy.source, TaskSource::User);
        assert_eq!(TaskSource::ConversationTurn.as_str(), "conversation_turn");
        assert_eq!(TaskSource::SideQuestion.as_str(), "side_question");
        assert_eq!(TaskSource::Delegated.as_str(), "delegated");
        assert_eq!(TaskSource::Automation.as_str(), "automation");
        assert_eq!(
            TaskSource::ConversationWorktree.as_str(),
            "conversation_worktree"
        );
    }

    #[test]
    fn asked_by_is_optional_and_round_trips() {
        let task = Task::new("Reply", "Output");
        assert!(task.asked_by.is_none());
        let value = serde_json::to_value(&task).unwrap();
        assert!(value.get("asked_by").is_none());

        let legacy: Task = serde_json::from_value(serde_json::json!({
            "id": "legacy",
            "description": "Old task",
            "expected_output": "Output",
            "assigned_agent": null,
            "context_tasks": [],
            "status": "pending",
        }))
        .unwrap();
        assert!(legacy.asked_by.is_none());

        let attributed = task.clone().with_asked_by(AskerAttribution {
            name: "Ada Lovelace".into(),
            platform: IntegrationKind::Slack,
            user_id: UserId::new("bridge:slack:i1:U1"),
        });
        assert_eq!(
            attributed.asked_by.as_ref().unwrap().line(),
            "asked by Ada Lovelace via Slack"
        );
        let value = serde_json::to_value(&attributed).unwrap();
        assert_eq!(value["asked_by"]["platform"], "slack");
        let restored: Task = serde_json::from_value(value).unwrap();
        assert_eq!(restored.asked_by, attributed.asked_by);
    }

    #[test]
    fn an_attribution_name_is_clipped_on_a_character_boundary() {
        let long = "é".repeat(AskerAttribution::MAX_NAME_CHARS + 10);
        let attribution = AskerAttribution {
            name: long,
            platform: IntegrationKind::Telegram,
            user_id: UserId::new("bridge:telegram:i1:42"),
        };
        let line = attribution.line();
        let expected: String = "é".repeat(AskerAttribution::MAX_NAME_CHARS);
        assert_eq!(line, format!("asked by {expected}… via Telegram"));
    }

    #[test]
    fn only_turn_sources_are_turns() {
        assert!(!TaskSource::User.is_turn());
        // Delegated work is the user's, one step removed, so it stays visible
        // with their own work (ADR-0086).
        assert!(!TaskSource::Delegated.is_turn());
        // Automation runs are work the user can open and cancel (ADR-0090).
        assert!(!TaskSource::Automation.is_turn());
        for source in [
            TaskSource::ChannelTurn,
            TaskSource::ConversationTurn,
            TaskSource::SideQuestion,
            TaskSource::ConversationWorktree,
        ] {
            assert!(source.is_turn(), "{source:?} is a turn, not a work item");
        }
    }
}
