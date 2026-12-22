//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

/// The composer's slash command catalogue, fetched once per frontend session.
#[tauri::command]
pub fn list_commands() -> Vec<CommandInfo> {
    command_catalogue().iter().map(command_info).collect()
}

/// One composer command with its arguments filled in.
#[derive(Debug, Clone, Serialize)]
pub struct CommandInvocationView {
    pub name: String,
    pub args: Vec<String>,
    pub raw_args: String,
}

/// The outcome of reading composer input as a slash command.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CommandParseView {
    NotACommand,
    Invocation(CommandInvocationView),
    Unknown { name: String },
    MissingArgument { name: String, usage: String },
}

/// Read composer input as a slash command.
///
/// Called once per Enter press while the draft starts with `/`, so typing
/// never costs an IPC round trip.
#[tauri::command]
pub fn parse_command(input: String) -> CommandParseView {
    match command_parse(&input) {
        CommandParse::NotACommand => CommandParseView::NotACommand,
        CommandParse::Invocation(invocation) => {
            CommandParseView::Invocation(CommandInvocationView {
                name: invocation.name,
                args: invocation.args,
                raw_args: invocation.raw_args,
            })
        }
        CommandParse::Unknown { name } => CommandParseView::Unknown { name },
        CommandParse::MissingArgument { name, usage } => {
            CommandParseView::MissingArgument { name, usage }
        }
    }
}

/// Sync a local client's automation runtime with this window's active model
/// provider and tools, so a local automation run answers the way an
/// interactive task does (ADR-0090).
pub(crate) fn sync_automation_runtime(state: &WindowSession) {
    let Some(client) = state.local_client.as_ref() else {
        return;
    };
    let (llm, model) = state.runtime_model();
    // A precheck runs in the profile's folder: the same root the device's
    // file tools use.
    let precheck_dir = state
        .database_path
        .parent()
        .map(Path::to_path_buf)
        .or_else(|| Some(state.database_dir.clone()));
    client.set_automation_runtime(cowbot_client::LocalAutomationRuntime {
        llm,
        tools: state.tools.clone(),
        model,
        use_model_permissions: state.uses_remote_model(),
        precheck_dir,
    });
}

/// The preset fields behind a schedule expression, when it is one of the four
/// preset shapes; the edit form shows those fields instead of the raw string.
#[tauri::command]
pub fn automation_preset_fields(
    expression: String,
) -> Option<cowbot_core::automation::PresetFields> {
    cowbot_core::automation::preset_fields(&expression)
}
