//! Automations: a prompt that runs on a schedule or a connector event
//! (ADR-0090).
//!
//! This module holds the records a surface reads or writes. Evaluation, run
//! history, precheck execution, and enqueuing live in `cowbot-service`; the
//! schedule grammar lives in [`schedule`].

pub mod schedule;

pub use schedule::{
    canonical_expression, describe_schedule, parse_timezone, preset_fields, preset_rrule,
    validate_schedule, AutomationSchedule, AutomationSchedulePreset, ParsedSchedule, PresetFields,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agent::AgentId;
use crate::approval::ApprovalLevel;
use crate::channel::ChannelId;
use crate::error::{CowError, CowResult};
use crate::identity::WorkspaceId;
use crate::integration::IntegrationKind;
use crate::task::TaskId;

/// Default timeout for a precheck command, in seconds.
pub const DEFAULT_PRECHECK_TIMEOUT_SECONDS: u32 = 60;
/// Default missed-run grace, in minutes.
pub const DEFAULT_MISSED_RUN_GRACE_MINUTES: u32 = 30;
/// Shortest accepted missed-run grace, in minutes.
///
/// A ticker polls on an interval (30 s in the desktop and server), so a zero
/// grace would record every occurrence as missed whenever a poll lands even a
/// moment after the scheduled time (issue #373).
pub const MIN_MISSED_RUN_GRACE_MINUTES: u32 = 1;
/// Longest accepted missed-run grace, in minutes (seven days).
pub const MAX_MISSED_RUN_GRACE_MINUTES: u32 = 7 * 24 * 60;
/// Longest accepted precheck timeout, in seconds (one hour).
pub const MAX_PRECHECK_TIMEOUT_SECONDS: u32 = 3600;
/// The host shell a precheck runs in, as the settings screen names it.
///
/// Kept as one function so the engine and the interface never disagree about
/// which shell actually executes the command (issue #367).
pub fn precheck_shell_label() -> &'static str {
    if cfg!(windows) {
        "cmd /C"
    } else {
        "sh -c"
    }
}
/// Longest accepted automation name, in characters.
pub const MAX_AUTOMATION_NAME_CHARS: usize = 80;
/// Longest accepted prompt, in characters.
pub const MAX_AUTOMATION_PROMPT_CHARS: usize = 20_000;
/// Longest accepted precheck command, in characters.
pub const MAX_PRECHECK_COMMAND_CHARS: usize = 4_000;

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Unique identifier for an automation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AutomationId(pub String);

impl AutomationId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn random() -> Self {
        Self(Uuid::new_v4().to_string())
    }
}

impl std::fmt::Display for AutomationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// Unique identifier for one automation run.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AutomationRunId(pub String);

impl AutomationRunId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn random() -> Self {
        Self(Uuid::new_v4().to_string())
    }
}

impl std::fmt::Display for AutomationRunId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// What a connector event must satisfy to start an automation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationEventKind {
    /// Any inbound message that reaches a bound channel.
    Message,
    /// Only a message that addresses the bot.
    #[default]
    Mention,
}

impl AutomationEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Mention => "mention",
        }
    }

    /// Whether an inbound message of this shape fires the trigger.
    pub fn matches(self, addresses_bot: bool) -> bool {
        match self {
            Self::Message => true,
            Self::Mention => addresses_bot,
        }
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// The connector event that starts an automation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationEventTrigger {
    pub kind: AutomationEventKind,
    /// Restrict to one platform, or `None` for any bound integration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<IntegrationKind>,
}

impl AutomationEventTrigger {
    pub fn new(kind: AutomationEventKind) -> Self {
        Self {
            kind,
            platform: None,
        }
    }

    pub fn on_platform(mut self, platform: IntegrationKind) -> Self {
        self.platform = Some(platform);
        self
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// A shell command that runs before a scheduled attempt.
///
/// Exit code 0 continues; anything else, an error, or a timeout skips the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationPrecheck {
    pub command: String,
    #[serde(default = "default_precheck_timeout")]
    pub timeout_seconds: u32,
}

fn default_precheck_timeout() -> u32 {
    DEFAULT_PRECHECK_TIMEOUT_SECONDS
}

impl AutomationPrecheck {
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            timeout_seconds: DEFAULT_PRECHECK_TIMEOUT_SECONDS,
        }
    }

    pub fn with_timeout(mut self, seconds: u32) -> Self {
        self.timeout_seconds = seconds;
        self
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// An automation as stored: what to run, when, and with which permission mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Automation {
    pub id: AutomationId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    pub prompt: String,
    pub assignee: AgentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<ChannelId>,
    /// Permission mode every run's assignment carries.
    pub approval_level: ApprovalLevel,
    /// Schedule expression and timezone. `None` for an event-only automation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<AutomationSchedule>,
    /// Connector event that also starts this automation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<AutomationEventTrigger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precheck: Option<AutomationPrecheck>,
    pub enabled: bool,
    pub missed_run_grace_minutes: u32,
    /// The account that created the automation; runs are requested on its behalf.
    pub created_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<DateTime<Utc>>,
    /// The next scheduled occurrence, when a schedule is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Automation {
    /// The duration a scheduled occurrence may be late before it is recorded as
    /// missed instead of run.
    pub fn grace(&self) -> chrono::Duration {
        chrono::Duration::minutes(i64::from(self.missed_run_grace_minutes))
    }

    /// Whether this automation should be considered for `workspace_id`.
    pub fn in_workspace(&self, workspace_id: &WorkspaceId) -> bool {
        &self.workspace_id == workspace_id
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// A request to create an automation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewAutomation {
    pub name: String,
    pub prompt: String,
    pub assignee: AgentId,
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    #[serde(default)]
    pub approval_level: ApprovalLevel,
    #[serde(default)]
    pub schedule: Option<AutomationSchedule>,
    #[serde(default)]
    pub event: Option<AutomationEventTrigger>,
    #[serde(default)]
    pub precheck: Option<AutomationPrecheck>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_missed_grace")]
    pub missed_run_grace_minutes: u32,
}

fn default_enabled() -> bool {
    true
}

fn default_missed_grace() -> u32 {
    DEFAULT_MISSED_RUN_GRACE_MINUTES
}

impl NewAutomation {
    pub fn new(name: impl Into<String>, prompt: impl Into<String>, assignee: AgentId) -> Self {
        Self {
            name: name.into(),
            prompt: prompt.into(),
            assignee,
            channel_id: None,
            approval_level: ApprovalLevel::default(),
            schedule: None,
            event: None,
            precheck: None,
            enabled: true,
            missed_run_grace_minutes: DEFAULT_MISSED_RUN_GRACE_MINUTES,
        }
    }

    /// Validate the fields and normalize what can be normalized.
    ///
    /// At least one trigger and at least one of the two trigger kinds is
    /// required; the schedule is canonicalized and checked to have an
    /// occurrence.
    pub fn validate(mut self) -> CowResult<Self> {
        self.name = validate_name(&self.name)?;
        self.prompt = validate_prompt(&self.prompt)?;
        if self.schedule.is_none() && self.event.is_none() {
            return Err(CowError::Config(
                "an automation needs a schedule or a connector event".into(),
            ));
        }
        if let Some(schedule) = &self.schedule {
            self.schedule = Some(validate_schedule(&schedule.expression, &schedule.timezone)?);
        }
        validate_grace(self.missed_run_grace_minutes)?;
        self.precheck = validate_precheck(self.precheck)?;
        self.event = validate_event(self.event);
        Ok(self)
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// A partial update. `None` leaves a field unchanged; a nested `Some(None)`
/// clears a nullable field.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_level: Option<ApprovalLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missed_run_grace_minutes: Option<u32>,
    /// `None` leaves the channel; `Some(None)` clears it.
    #[serde(
        default,
        deserialize_with = "nullable_field",
        skip_serializing_if = "Option::is_none"
    )]
    pub channel_id: Option<Option<ChannelId>>,
    /// `None` leaves the schedule; `Some(None)` clears it.
    #[serde(
        default,
        deserialize_with = "nullable_field",
        skip_serializing_if = "Option::is_none"
    )]
    pub schedule: Option<Option<AutomationSchedule>>,
    /// `None` leaves the event trigger; `Some(None)` clears it.
    #[serde(
        default,
        deserialize_with = "nullable_field",
        skip_serializing_if = "Option::is_none"
    )]
    pub event: Option<Option<AutomationEventTrigger>>,
    /// `None` leaves the precheck; `Some(None)` clears it.
    #[serde(
        default,
        deserialize_with = "nullable_field",
        skip_serializing_if = "Option::is_none"
    )]
    pub precheck: Option<Option<AutomationPrecheck>>,
}

/// Read an absent field as `None`, a `null` as `Some(None)`, and a value as
/// `Some(Some(value))`.
///
fn nullable_field<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

impl AutomationUpdate {
    /// Apply this update to `current` and validate the result.
    pub fn apply(&self, current: &Automation) -> CowResult<Automation> {
        let mut next = current.clone();
        if let Some(name) = &self.name {
            next.name = validate_name(name)?;
        }
        if let Some(prompt) = &self.prompt {
            next.prompt = validate_prompt(prompt)?;
        }
        if let Some(assignee) = &self.assignee {
            next.assignee = assignee.clone();
        }
        if let Some(level) = self.approval_level {
            next.approval_level = level;
        }
        if let Some(enabled) = self.enabled {
            next.enabled = enabled;
        }
        if let Some(grace) = self.missed_run_grace_minutes {
            validate_grace(grace)?;
            next.missed_run_grace_minutes = grace;
        }
        if let Some(channel_id) = &self.channel_id {
            next.channel_id = channel_id.clone();
        }
        if let Some(schedule) = &self.schedule {
            next.schedule = match schedule {
                Some(schedule) => {
                    Some(validate_schedule(&schedule.expression, &schedule.timezone)?)
                }
                None => None,
            };
        }
        if let Some(event) = &self.event {
            next.event = validate_event(event.clone());
        }
        if let Some(precheck) = &self.precheck {
            next.precheck = validate_precheck(precheck.clone())?;
        }
        if next.schedule.is_none() && next.event.is_none() {
            return Err(CowError::Config(
                "an automation needs a schedule or a connector event".into(),
            ));
        }
        next.updated_at = Utc::now();
        Ok(next)
    }

    /// Whether the schedule changed, which requires recomputing `next_run_at`.
    pub fn changes_schedule(&self) -> bool {
        self.schedule.is_some()
    }
}

fn validate_name(name: &str) -> CowResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(CowError::Config("an automation needs a name".into()));
    }
    if trimmed.chars().count() > MAX_AUTOMATION_NAME_CHARS {
        return Err(CowError::Config(format!(
            "an automation name is limited to {MAX_AUTOMATION_NAME_CHARS} characters"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_prompt(prompt: &str) -> CowResult<String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err(CowError::Config("an automation needs a prompt".into()));
    }
    if trimmed.chars().count() > MAX_AUTOMATION_PROMPT_CHARS {
        return Err(CowError::Config(format!(
            "an automation prompt is limited to {MAX_AUTOMATION_PROMPT_CHARS} characters"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_grace(minutes: u32) -> CowResult<()> {
    if minutes < MIN_MISSED_RUN_GRACE_MINUTES {
        return Err(CowError::Config(format!(
            "missed-run grace must be at least {MIN_MISSED_RUN_GRACE_MINUTES} minute"
        )));
    }
    if minutes > MAX_MISSED_RUN_GRACE_MINUTES {
        return Err(CowError::Config(format!(
            "missed-run grace is limited to {MAX_MISSED_RUN_GRACE_MINUTES} minutes"
        )));
    }
    Ok(())
}

fn validate_precheck(
    precheck: Option<AutomationPrecheck>,
) -> CowResult<Option<AutomationPrecheck>> {
    let Some(mut precheck) = precheck else {
        return Ok(None);
    };
    precheck.command = precheck.command.trim().to_string();
    if precheck.command.is_empty() {
        return Err(CowError::Config(
            "a precheck needs a command; omit the precheck to clear it".into(),
        ));
    }
    if precheck.command.chars().count() > MAX_PRECHECK_COMMAND_CHARS {
        return Err(CowError::Config(format!(
            "a precheck command is limited to {MAX_PRECHECK_COMMAND_CHARS} characters"
        )));
    }
    if precheck.timeout_seconds == 0 || precheck.timeout_seconds > MAX_PRECHECK_TIMEOUT_SECONDS {
        return Err(CowError::Config(format!(
            "a precheck timeout must be between 1 and {MAX_PRECHECK_TIMEOUT_SECONDS} seconds"
        )));
    }
    Ok(Some(precheck))
}

fn validate_event(event: Option<AutomationEventTrigger>) -> Option<AutomationEventTrigger> {
    event
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// What started one automation run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationRunTrigger {
    Scheduled,
    Event,
    Manual,
}

impl AutomationRunTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Event => "event",
            Self::Manual => "manual",
        }
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// How one automation run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationRunOutcome {
    /// The run was enqueued and its assignment has not settled yet.
    Running,
    /// The task completed.
    Ran,
    /// The scheduler or assignment returned an error.
    Failed,
    /// The precheck did not exit 0; nothing was enqueued.
    SkippedPrecheck,
    /// The requester account has no available credit.
    SkippedBudget,
    /// The occurrence was older than the missed-run grace.
    SkippedMissed,
}

impl AutomationRunOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ran => "ran",
            Self::Failed => "failed",
            Self::SkippedPrecheck => "skipped_precheck",
            Self::SkippedBudget => "skipped_budget",
            Self::SkippedMissed => "skipped_missed",
        }
    }

    /// Whether the run has reached a final outcome.
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Running)
    }
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// The outcome of a precheck-only test (issue #367).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrecheckOutcome {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub output: Option<String>,
    pub detail: String,
    /// The shell that executed the command (`cmd /C` or `sh -c`).
    pub shell: String,
}

#[cfg_attr(feature = "bindings", derive(ts_rs::TS), ts(export))]
/// One attempt of an automation, scheduled, event-triggered, or manual.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationRun {
    pub id: AutomationRunId,
    pub automation_id: AutomationId,
    pub trigger: AutomationRunTrigger,
    pub outcome: AutomationRunOutcome,
    /// The occurrence this attempt is for (the schedule slot, or when the
    /// event or manual request arrived).
    pub scheduled_for: DateTime<Utc>,
    /// The task the attempt enqueued, once one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// A short reason for the outcome, for example a precheck's exit code or
    /// the error that failed the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precheck_exit_code: Option<i32>,
    /// Bounded tail of the precheck's combined output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precheck_output: Option<String>,
    /// Why the post-run channel delivery failed, when executing the task
    /// succeeded but posting its output did not (issue #375). `None` means no
    /// channel was configured, the output was empty, or delivery succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_error: Option<String>,
    pub started_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
}

impl AutomationRun {
    pub fn new(
        automation_id: AutomationId,
        trigger: AutomationRunTrigger,
        scheduled_for: DateTime<Utc>,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: AutomationRunId::random(),
            automation_id,
            trigger,
            outcome: AutomationRunOutcome::Running,
            scheduled_for,
            task_id: None,
            detail: None,
            precheck_exit_code: None,
            precheck_output: None,
            delivery_error: None,
            started_at: now,
            finished_at: None,
        }
    }

    /// Whether execution succeeded but posting its output failed.
    pub fn delivery_failed(&self) -> bool {
        self.delivery_error.is_some()
    }

    /// The channel message id recorded once a retry delivered the output.
    pub fn delivered_message_id(&self) -> Option<&str> {
        self.detail
            .as_deref()
            .and_then(|detail| detail.strip_prefix("delivered to channel as message "))
    }

    /// Whether this run's attempt did not enqueue work.
    pub fn is_skip(&self) -> bool {
        matches!(
            self.outcome,
            AutomationRunOutcome::SkippedPrecheck
                | AutomationRunOutcome::SkippedBudget
                | AutomationRunOutcome::SkippedMissed
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> NewAutomation {
        let mut new = NewAutomation::new("Nightly triage", "Triage the inbox", AgentId::new("a1"));
        new.schedule = Some(AutomationSchedule {
            expression: "freq=daily;byhour=9".into(),
            timezone: "UTC".into(),
        });
        new
    }

    #[test]
    fn validation_canonicalizes_the_schedule_and_requires_a_trigger() {
        let validated = sample().validate().unwrap();
        assert_eq!(
            validated.schedule.as_ref().unwrap().expression,
            "FREQ=DAILY;BYHOUR=9"
        );

        let mut none = NewAutomation::new("No trigger", "Prompt", AgentId::new("a1"));
        let error = none.clone().validate().unwrap_err().to_string();
        assert!(error.contains("schedule or a connector event"), "{error}");

        none.event = Some(AutomationEventTrigger::new(AutomationEventKind::Message));
        assert!(none.validate().is_ok());
    }

    #[test]
    fn validation_refuses_empty_name_and_prompt_and_bad_precheck() {
        let mut empty_name = sample();
        empty_name.name = "  ".into();
        assert!(empty_name.validate().is_err());

        let mut empty_prompt = sample();
        empty_prompt.prompt = "".into();
        assert!(empty_prompt.validate().is_err());

        let mut zero_timeout = sample();
        zero_timeout.precheck = Some(AutomationPrecheck::new("true").with_timeout(0));
        assert!(zero_timeout.validate().is_err());

        let mut huge_grace = sample();
        huge_grace.missed_run_grace_minutes = MAX_MISSED_RUN_GRACE_MINUTES + 1;
        assert!(huge_grace.validate().is_err());

        let mut zero_grace = sample();
        zero_grace.missed_run_grace_minutes = 0;
        let error = zero_grace.validate().unwrap_err().to_string();
        assert!(error.contains("at least 1 minute"), "{error}");
        let mut min_grace = sample();
        min_grace.missed_run_grace_minutes = MIN_MISSED_RUN_GRACE_MINUTES;
        assert!(min_grace.validate().is_ok());
    }

    #[test]
    fn update_distinguishes_unchanged_from_clear() {
        let validated = sample().validate().unwrap();
        let created_at = Utc::now();
        let current = Automation {
            id: AutomationId::random(),
            workspace_id: WorkspaceId::new("w"),
            name: validated.name,
            prompt: validated.prompt,
            assignee: validated.assignee,
            channel_id: None,
            approval_level: validated.approval_level,
            schedule: validated.schedule,
            event: None,
            precheck: Some(AutomationPrecheck::new("true")),
            enabled: true,
            missed_run_grace_minutes: validated.missed_run_grace_minutes,
            created_by: "u1".into(),
            last_run_at: None,
            next_run_at: None,
            created_at,
            updated_at: created_at,
        };

        // Leaving schedule alone keeps it and the precheck.
        let unchanged = AutomationUpdate {
            name: Some("Renamed".into()),
            ..AutomationUpdate::default()
        };
        let next = unchanged.apply(&current).unwrap();
        assert_eq!(next.name, "Renamed");
        assert!(next.schedule.is_some());
        assert!(next.precheck.is_some());

        // Clearing the precheck via Some(None) removes it.
        let clear_precheck = AutomationUpdate {
            precheck: Some(None),
            ..AutomationUpdate::default()
        };
        let next = clear_precheck.apply(&current).unwrap();
        assert!(next.precheck.is_none());

        // Clearing the schedule while an event trigger exists is allowed.
        let clear_schedule = AutomationUpdate {
            schedule: Some(None),
            event: Some(Some(AutomationEventTrigger::new(
                AutomationEventKind::Mention,
            ))),
            ..AutomationUpdate::default()
        };
        let next = clear_schedule.apply(&current).unwrap();
        assert!(next.schedule.is_none());

        // A JSON patch serializes correctly for the two cases.
        let json = serde_json::to_value(&clear_precheck).unwrap();
        assert_eq!(json["precheck"], serde_json::Value::Null);
        assert!(json.get("name").is_none());

        // Deserializing: absent leaves alone, null clears, a value replaces.
        let parsed: AutomationUpdate =
            serde_json::from_value(serde_json::json!({ "precheck": null, "name": "X" })).unwrap();
        assert_eq!(parsed.precheck, Some(None));
        assert_eq!(parsed.name.as_deref(), Some("X"));
        assert_eq!(parsed.schedule, None);
        let parsed: AutomationUpdate =
            serde_json::from_value(serde_json::json!({ "schedule": { "expression": "FREQ=DAILY;BYHOUR=9", "timezone": "UTC" } }))
                .unwrap();
        assert!(parsed.schedule.as_ref().unwrap().is_some());
    }

    #[test]
    fn event_kinds_match_by_address() {
        assert!(AutomationEventKind::Message.matches(false));
        assert!(AutomationEventKind::Message.matches(true));
        assert!(!AutomationEventKind::Mention.matches(false));
        assert!(AutomationEventKind::Mention.matches(true));
    }
}
