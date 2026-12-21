mod config;

use clap::{Parser, Subcommand, ValueEnum};
use cowbot_agent::{AgentInstance, Crew, StandardRoles};
use cowbot_client::{Client, LocalAutomationRuntime, LocalClient, MemoryFilter, NewMemory};
use cowbot_core::agent::AgentId;
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::automation::{
    describe_schedule, AutomationEventKind, AutomationEventTrigger, AutomationId,
    AutomationPrecheck, AutomationSchedule, AutomationUpdate, NewAutomation,
};
use cowbot_core::channel::{ChannelId, ChannelMessage, Sender};
use cowbot_core::event::EventPayload;
use cowbot_core::external_bot::{ExternalBotPlan, ExternalBotPlanItem, ExternalBotReconnectItem};
use cowbot_core::memory::{MemoryKind, MemoryStatus};
use cowbot_core::task::Task;
use cowbot_llm::{LlmProvider, MockLlmProvider, OpenAiCompatibleProvider};
use cowbot_service::{ChannelTurnOptions, CrewRunOptions, WhereFrom};
use cowbot_store::Store;
use cowbot_tools::{
    CodeExecutionTool, ReadFileTool, SandboxBackend, SubprocessSandbox, ToolRegistry, WriteFileTool,
};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader, Lines};
use tracing::Level;
use tracing_subscriber::FmtSubscriber;

use config::{FileConfig, Overrides, Settings};

#[derive(Parser)]
#[command(name = "cowbot")]
#[command(author = "CowBot Contributors")]
#[command(version)]
#[command(about = "CowBot: High-performance Multi-Agent Collaboration Platform in Rust", long_about = None)]
struct Cli {
    #[arg(short, long, global = true)]
    verbose: bool,

    /// Path to the configuration file (defaults to ./cowbot.toml)
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize the local database and workspace
    Init {
        /// SQLite database path
        #[arg(long, env = "COWBOT_DB")]
        db: Option<PathBuf>,
    },

    /// Run an autonomous multi-agent crew on an engineering task
    Run {
        /// The objective or task prompt to execute
        #[arg(short, long)]
        task: String,

        /// Model name to use (e.g. gpt-4o, deepseek-chat, llama3)
        #[arg(short, long)]
        model: Option<String>,

        /// Custom OpenAI-compatible base URL (e.g. http://localhost:11434/v1 for Ollama)
        #[arg(long, env = "OPENAI_BASE_URL")]
        base_url: Option<String>,

        /// API key for the LLM provider
        #[arg(long, env = "OPENAI_API_KEY")]
        api_key: Option<String>,

        /// Use mock LLM provider for local dry-run testing
        #[arg(long)]
        dry_run: bool,

        /// SQLite database path
        #[arg(long, env = "COWBOT_DB")]
        db: Option<PathBuf>,

        /// Approval policy for tool calls
        #[arg(long, value_enum)]
        approval: Option<ApprovalLevelArg>,

        /// Maximum number of assignments to execute concurrently
        #[arg(long)]
        concurrency: Option<usize>,

        /// Post the crew's tasks into this channel
        #[arg(long)]
        channel: Option<String>,
    },

    /// Inspect registered tools and test sandbox code execution
    Tools,

    /// Export the local workspace to a `.cowpkg` file
    Export {
        /// Destination path for the package
        #[arg(short, long)]
        output: PathBuf,

        /// SQLite database path
        #[arg(long, env = "COWBOT_DB")]
        db: Option<PathBuf>,
    },

    /// Import a `.cowpkg` file as a new workspace
    Import {
        /// Path to the package to import
        #[arg(short, long)]
        input: PathBuf,

        /// SQLite database path
        #[arg(long, env = "COWBOT_DB")]
        db: Option<PathBuf>,
    },

    /// Review and import another bot application's folder (ADR-0094)
    ImportBot {
        /// Folder to scan (read-only)
        #[arg(long)]
        folder: PathBuf,
        /// Write the planned items; without this flag the plan is only shown
        #[arg(long)]
        apply: bool,
        /// SQLite database path
        #[arg(long, env = "COWBOT_DB")]
        db: Option<PathBuf>,
    },

    /// List or create collaboration channels
    Channel {
        #[command(subcommand)]
        command: ChannelCommands,
    },

    /// List or post channel messages
    Message {
        #[command(subcommand)]
        command: MessageCommands,
    },

    /// List, add, or archive workspace memory
    Memory {
        #[command(subcommand)]
        command: MemoryCommands,
    },

    /// Manage scheduled and event-triggered automations (ADR-0090)
    Automation {
        #[command(subcommand)]
        command: AutomationCommands,
    },
}

#[derive(Subcommand)]
enum ChannelCommands {
    /// List channels in the local workspace
    List,
    /// Create a channel
    Create {
        /// Channel name
        #[arg(long)]
        name: String,
        /// Optional channel topic
        #[arg(long, default_value = "")]
        topic: String,
    },
}

#[derive(Subcommand)]
enum MessageCommands {
    /// List messages in a channel
    List {
        /// Channel id
        #[arg(long)]
        channel: String,
        /// Maximum number of messages to return
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// Post a message to a channel
    Post {
        /// Channel id
        #[arg(long)]
        channel: String,
        /// Message content
        #[arg(long)]
        content: String,
        /// Optional thread id
        #[arg(long)]
        thread: Option<String>,
        /// Let agents mentioned in the message answer before exiting
        #[arg(long)]
        wait: bool,
        /// API key for the mentioned agents' model (defaults to OPENAI_API_KEY)
        #[arg(long, env = "OPENAI_API_KEY", hide_env_values = true)]
        api_key: Option<String>,
        /// Run mentioned agents against the offline mock model
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum MemoryCommands {
    /// List memory entries
    List {
        /// Filter by status (active, pending, or archived)
        #[arg(long)]
        status: Option<String>,
        /// Filter by owning agent id
        #[arg(long)]
        agent: Option<String>,
        /// Filter by conversation or channel id
        #[arg(long)]
        channel: Option<String>,
    },
    /// Add a memory entry
    Add {
        /// Entry content
        #[arg(long)]
        content: String,
        /// Kind: fact, preference, decision, summary, or note
        #[arg(long, default_value = "fact")]
        kind: String,
        /// Owning agent id
        #[arg(long)]
        agent: Option<String>,
        /// Conversation or channel id
        #[arg(long)]
        channel: Option<String>,
        /// Recall this entry before scored entries
        #[arg(long)]
        pinned: bool,
    },
    /// Archive a memory entry
    Archive {
        /// Entry id
        id: String,
    },
}

#[derive(Subcommand)]
enum AutomationCommands {
    /// List automations in the local workspace
    List,
    /// Create an automation (schedule expression and/or connector event)
    Create {
        /// Automation name
        #[arg(long)]
        name: String,
        /// Prompt the assignee runs
        #[arg(long)]
        prompt: String,
        /// Assignee agent id
        #[arg(long)]
        assignee: String,
        /// Cron expression or bounded RRULE, in the timezone below
        #[arg(long)]
        schedule: Option<String>,
        /// IANA timezone the schedule is read in
        #[arg(long, default_value = "UTC")]
        timezone: String,
        /// Start on a connector event: message or mention
        #[arg(long, value_enum)]
        event: Option<AutomationEventArg>,
        /// Restrict the connector event to one platform kind
        #[arg(long)]
        event_platform: Option<String>,
        /// Shell command that must exit 0 before a scheduled attempt
        #[arg(long)]
        precheck: Option<String>,
        /// Precheck timeout in seconds
        #[arg(long)]
        precheck_timeout: Option<u32>,
        /// Post the result to this channel
        #[arg(long)]
        channel: Option<String>,
        /// Permission mode for runs
        #[arg(long, value_enum)]
        approval: Option<ApprovalLevelArg>,
        /// Create the automation paused
        #[arg(long)]
        disabled: bool,
        /// Minutes a scheduled occurrence may be late before it is skipped
        #[arg(long)]
        grace_minutes: Option<u32>,
    },
    /// Show one automation
    Show {
        /// Automation id
        id: String,
    },
    /// Enable or disable an automation
    Toggle {
        /// Automation id
        id: String,
        /// Pause the automation
        #[arg(long)]
        disable: bool,
    },
    /// Delete an automation and its run history
    Remove {
        /// Automation id
        id: String,
    },
    /// List recent runs of an automation
    Runs {
        /// Automation id
        id: String,
        /// Maximum number of runs
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Run an automation now with the mock provider (bypasses the precheck)
    RunNow {
        /// Automation id
        id: String,
        /// Run against the offline mock model instead of a configured provider
        #[arg(long, default_value_t = true)]
        dry_run: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum AutomationEventArg {
    Message,
    Mention,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum ApprovalLevelArg {
    Ask,
    AcceptEdits,
    SafeAuto,
    PlanOnly,
    Trusted,
}

impl From<ApprovalLevelArg> for ApprovalLevel {
    fn from(value: ApprovalLevelArg) -> Self {
        match value {
            ApprovalLevelArg::Ask => ApprovalLevel::Ask,
            ApprovalLevelArg::AcceptEdits => ApprovalLevel::AcceptEdits,
            ApprovalLevelArg::SafeAuto => ApprovalLevel::SafeAuto,
            ApprovalLevelArg::PlanOnly => ApprovalLevel::PlanOnly,
            ApprovalLevelArg::Trusted => ApprovalLevel::Trusted,
        }
    }
}

async fn export_package(output: PathBuf, settings: &Settings) -> anyhow::Result<()> {
    let store = Store::connect(&settings.db).await?;
    store.migrate().await?;
    let context = cowbot_service::bootstrap_local(&store).await?;

    let bytes = cowbot_package::export_workspace(&store, &context.workspace.id).await?;
    std::fs::write(&output, &bytes)?;

    println!("Exported workspace to {}", output.display());
    println!("  bytes:     {}", bytes.len());
    println!("  workspace: {}", context.workspace.name);
    Ok(())
}

async fn import_package(input: PathBuf, settings: &Settings) -> anyhow::Result<()> {
    let bytes = std::fs::read(&input)?;

    // Verify before touching the database (`Store::connect` creates the file)
    // and keep the manifest for the printed summary; `import_workspace`
    // re-verifies the same in-memory bytes as its own precondition, which costs
    // a second hash pass but keeps the "nothing written before verification"
    // guarantee in one place rather than splitting it across two callers.
    let manifest = cowbot_package::inspect(&bytes)?;
    let store = Store::connect(&settings.db).await?;
    store.migrate().await?;
    let summary = cowbot_package::import_workspace(&store, &bytes).await?;

    println!("Imported package from {}", input.display());
    println!(
        "  workspace:    {} ({})",
        summary.workspace_name, summary.workspace_id
    );
    println!("  exported by:  {}", manifest.exported_by.workspace_name);
    println!(
        "  contents:     {} channels, {} messages, {} agents, {} tasks, {} runs, \
         {} conversations, {} context entries, {} memory notes, {} memory entries",
        summary.channels,
        summary.messages,
        summary.agents,
        summary.tasks,
        summary.runs,
        summary.conversations,
        summary.context_entries,
        summary.memory_notes,
        summary.memory_entries
    );
    Ok(())
}

fn print_external_bot_item(item: &ExternalBotPlanItem) {
    let mut line = format!("  [{}] {} ({})", item.kind.as_str(), item.name, item.source);
    if let Some(count) = item.count {
        line.push_str(&format!(" x{count}"));
    }
    if let Some(reason) = item.reason {
        line.push_str(&format!(" - {}", reason.as_str()));
    }
    if !item.summary.is_empty() {
        line.push_str(&format!(": {}", item.summary));
    }
    println!("{line}");
}

fn print_external_bot_group(label: &str, items: &[ExternalBotPlanItem]) {
    println!("\n{label}:");
    if items.is_empty() {
        println!("  (none)");
        return;
    }
    for item in items {
        print_external_bot_item(item);
    }
}

fn print_external_bot_reconnect(items: &[ExternalBotReconnectItem]) {
    if items.is_empty() {
        return;
    }
    println!("\nReconnect:");
    for item in items {
        let platform = item
            .platform
            .map(|platform| format!(" [{}]", platform.as_str()))
            .unwrap_or_default();
        let requires = if item.requires.is_empty() {
            String::new()
        } else {
            format!(" needs {}", item.requires.join(", "))
        };
        let detail = if item.detail.is_empty() {
            String::new()
        } else {
            format!(": {}", item.detail)
        };
        println!(
            "  - {}{platform}{requires}{detail} ({})",
            item.name, item.source
        );
    }
}

fn print_external_bot_plan(plan: &ExternalBotPlan) {
    println!("Plan for {} ({})", plan.bot_name, plan.folder);
    println!(
        "  scanned {} file(s); {} secret-looking line(s) dropped{}",
        plan.files_scanned,
        plan.secret_lines_dropped,
        if plan.existing_import {
            "; this folder was imported before (update)"
        } else {
            ""
        }
    );
    for warning in &plan.warnings {
        println!("  warning: {warning}");
    }
    print_external_bot_group("Comes over", &plan.comes_over);
    print_external_bot_group("Changes", &plan.changes);
    print_external_bot_group("Stays behind", &plan.stays_behind);
    print_external_bot_reconnect(&plan.reconnect);
}

async fn import_external_bot(
    folder: PathBuf,
    apply: bool,
    settings: &Settings,
) -> anyhow::Result<()> {
    let client = LocalClient::open(&settings.db).await?;
    let plan = client.preview_external_bot(&folder).await?;
    print_external_bot_plan(&plan);
    if !apply {
        println!("\nNothing was written. Re-run with --apply to import this plan.");
        return Ok(());
    }
    let result = client.apply_external_bot(&folder).await?;
    println!(
        "\nImported: {} created, {} updated, {} kept, {} automation(s) paused, {} secret-looking line(s) dropped.",
        result.created,
        result.updated,
        result.kept,
        result.automations_paused,
        result.secret_lines_dropped
    );
    print_external_bot_reconnect(&result.reconnect);
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    let log_level = if cli.verbose {
        Level::DEBUG
    } else {
        Level::INFO
    };

    let subscriber = FmtSubscriber::builder()
        .with_max_level(log_level)
        .with_target(false)
        .finish();
    let _ = tracing::subscriber::set_global_default(subscriber);

    let file: FileConfig = config::load(cli.config.as_deref())?;

    match cli.command {
        Commands::Init { db } => {
            let settings = config::resolve(
                Overrides {
                    db,
                    ..Overrides::default()
                },
                file,
            );
            initialize(&settings).await?;
        }
        Commands::Run {
            task,
            model,
            base_url,
            api_key,
            dry_run,
            db,
            approval,
            concurrency,
            channel,
        } => {
            let settings = config::resolve(
                Overrides {
                    db,
                    model,
                    base_url,
                    approval,
                    concurrency,
                },
                file,
            );
            run_crew(task, settings, api_key, dry_run, channel).await?;
        }
        Commands::Tools => {
            inspect_tools().await?;
        }
        Commands::Export { output, db } => {
            let settings = config::resolve(
                Overrides {
                    db,
                    ..Overrides::default()
                },
                file,
            );
            export_package(output, &settings).await?;
        }
        Commands::Import { input, db } => {
            let settings = config::resolve(
                Overrides {
                    db,
                    ..Overrides::default()
                },
                file,
            );
            import_package(input, &settings).await?;
        }
        Commands::ImportBot { folder, apply, db } => {
            let settings = config::resolve(
                Overrides {
                    db,
                    ..Overrides::default()
                },
                file,
            );
            import_external_bot(folder, apply, &settings).await?;
        }
        Commands::Channel { command } => {
            let settings = config::resolve(Overrides::default(), file);
            handle_channel(command, &settings).await?;
        }
        Commands::Message { command } => {
            let settings = config::resolve(Overrides::default(), file);
            handle_message(command, &settings).await?;
        }
        Commands::Memory { command } => {
            let settings = config::resolve(Overrides::default(), file);
            handle_memory(command, &settings).await?;
        }
        Commands::Automation { command } => {
            let settings = config::resolve(Overrides::default(), file);
            handle_automation(command, &settings).await?;
        }
    }

    Ok(())
}

async fn initialize(settings: &Settings) -> anyhow::Result<()> {
    let client = LocalClient::open(&settings.db).await?;
    let session = client.session().await?;

    println!("CowBot local workspace ready");
    println!("  database:  {}", settings.db.display());
    println!(
        "  owner:     {} <{}>",
        session.user.name, session.user.email
    );
    println!(
        "  workspace: {} ({})",
        session.workspace.name, session.workspace.id
    );

    Ok(())
}

/// Validate a channel id against the local workspace.
async fn require_channel(client: &LocalClient, channel: &str) -> anyhow::Result<ChannelId> {
    let channel_id = ChannelId::new(channel);
    let channels = client.list_channels().await?;
    if !channels.iter().any(|known| known.id == channel_id) {
        anyhow::bail!("channel '{channel_id}' was not found");
    }
    Ok(channel_id)
}

async fn handle_channel(command: ChannelCommands, settings: &Settings) -> anyhow::Result<()> {
    let client = LocalClient::open(&settings.db).await?;
    match command {
        ChannelCommands::List => list_channels(&client).await?,
        ChannelCommands::Create { name, topic } => {
            create_channel(&client, &name, &topic).await?;
        }
    }
    Ok(())
}

async fn list_channels(client: &LocalClient) -> anyhow::Result<()> {
    let channels = client.list_channels().await?;
    if channels.is_empty() {
        println!("No channels yet. Create one with `cowbot channel create --name <name>`.");
        return Ok(());
    }

    println!("Channels:");
    for channel in channels {
        if channel.topic.trim().is_empty() {
            println!("  {}  {}", channel.id, channel.name);
        } else {
            println!("  {}  {} — {}", channel.id, channel.name, channel.topic);
        }
    }
    Ok(())
}

async fn create_channel(client: &LocalClient, name: &str, topic: &str) -> anyhow::Result<()> {
    let channel = client.create_channel(name, topic).await?;
    println!("Created channel {} ({}).", channel.id, channel.name);
    Ok(())
}

async fn handle_message(command: MessageCommands, settings: &Settings) -> anyhow::Result<()> {
    let client = LocalClient::open(&settings.db).await?;
    match command {
        MessageCommands::List { channel, limit } => {
            list_messages(&client, &channel, limit).await?;
        }
        MessageCommands::Post {
            channel,
            content,
            thread,
            wait,
            api_key,
            dry_run,
        } => {
            let message = post_message(&client, &channel, &content, thread.as_deref()).await?;
            if wait {
                reply_to_mentions(&client, &message, settings, api_key, dry_run).await?;
            }
        }
    }
    Ok(())
}

async fn handle_memory(command: MemoryCommands, settings: &Settings) -> anyhow::Result<()> {
    let client = LocalClient::open(&settings.db).await?;
    match command {
        MemoryCommands::List {
            status,
            agent,
            channel,
        } => {
            let status = match status {
                Some(status) => Some(status.parse::<MemoryStatus>().map_err(|_| {
                    anyhow::anyhow!(
                        "unknown status '{status}' (expected active, pending, or archived)"
                    )
                })?),
                None => None,
            };
            let entries = client
                .list_memory_entries(&MemoryFilter {
                    status,
                    agent_id: agent.map(AgentId::new),
                    channel_id: channel.map(ChannelId::new),
                })
                .await?;
            if entries.is_empty() {
                println!("No memory entries match.");
                return Ok(());
            }
            println!("Memory entries:");
            for entry in entries {
                let scope = match (&entry.agent_id, &entry.channel_id) {
                    (Some(agent), Some(channel)) => {
                        format!("agent {} in {}", agent.0, channel.0)
                    }
                    (Some(agent), None) => format!("agent {}", agent.0),
                    (None, Some(channel)) => format!("conversation {}", channel.0),
                    (None, None) => "workspace".to_string(),
                };
                println!(
                    "  {}  [{}] ({}) {}{} — {}",
                    entry.id,
                    entry.status.as_str(),
                    entry.kind.as_str(),
                    scope,
                    if entry.pinned { " · pinned" } else { "" },
                    entry.content
                );
            }
        }
        MemoryCommands::Add {
            content,
            kind,
            agent,
            channel,
            pinned,
        } => {
            let kind = kind.parse::<MemoryKind>().map_err(|_| {
                anyhow::anyhow!(
                    "unknown kind '{kind}' (expected fact, preference, decision, summary, or note)"
                )
            })?;
            let new = NewMemory::user(content)
                .with_kind(kind)
                .with_scope(agent.map(AgentId::new), channel.map(ChannelId::new))
                .with_pinned(pinned);
            let saved = client.add_memory_entry(new).await?;
            println!(
                "Added memory entry {}{}.",
                saved.entry.id,
                if saved.redacted {
                    " (credentials redacted)"
                } else {
                    ""
                }
            );
        }
        MemoryCommands::Archive { id } => {
            let entry = client.archive_memory_entry(&id).await?;
            println!("Archived memory entry {}.", entry.id);
        }
    }
    Ok(())
}

async fn handle_automation(command: AutomationCommands, settings: &Settings) -> anyhow::Result<()> {
    let client = Arc::new(LocalClient::open(&settings.db).await?);
    match command {
        AutomationCommands::List => {
            let automations = client.list_automations().await?;
            if automations.is_empty() {
                println!("No automations yet. Create one with `cowbot automation create`.");
                return Ok(());
            }
            println!("Automations:");
            for automation in automations {
                println!(
                    "  {}  {}  [{}]  assignee {}  approval {}{}",
                    automation.id,
                    automation.name,
                    if automation.enabled {
                        "enabled"
                    } else {
                        "paused"
                    },
                    automation.assignee,
                    format!("{:?}", automation.approval_level).to_lowercase(),
                    automation
                        .next_run_at
                        .map(|next| format!("  next {next}"))
                        .unwrap_or_default()
                );
                if let Some(schedule) = &automation.schedule {
                    println!(
                        "      schedule: {} ({})",
                        describe_schedule(&schedule.expression),
                        schedule.timezone
                    );
                }
                if let Some(event) = &automation.event {
                    let platform = event
                        .platform
                        .map(|kind| format!(" on {}", kind.as_str()))
                        .unwrap_or_default();
                    println!("      event: {}{}", event.kind.as_str(), platform);
                }
                if let Some(precheck) = &automation.precheck {
                    println!("      precheck: {}", precheck.command);
                }
            }
        }
        AutomationCommands::Create {
            name,
            prompt,
            assignee,
            schedule,
            timezone,
            event,
            event_platform,
            precheck,
            precheck_timeout,
            channel,
            approval,
            disabled,
            grace_minutes,
        } => {
            let mut new = NewAutomation::new(name, prompt, AgentId::new(assignee));
            if let Some(expression) = schedule {
                new.schedule = Some(AutomationSchedule {
                    expression,
                    timezone,
                });
            } else if event.is_none() {
                anyhow::bail!("an automation needs --schedule or --event");
            }
            if let Some(event) = event {
                let kind = match event {
                    AutomationEventArg::Message => AutomationEventKind::Message,
                    AutomationEventArg::Mention => AutomationEventKind::Mention,
                };
                let mut trigger = AutomationEventTrigger::new(kind);
                if let Some(platform) = event_platform {
                    let kind = platform.parse().map_err(|()| {
                        anyhow::anyhow!(
                            "unknown platform '{platform}' (expected mattermost, telegram, slack, or feishu)"
                        )
                    })?;
                    trigger = trigger.on_platform(kind);
                }
                new.event = Some(trigger);
            }
            if let Some(command) = precheck {
                let mut check = AutomationPrecheck::new(command);
                if let Some(timeout) = precheck_timeout {
                    check = check.with_timeout(timeout);
                }
                new.precheck = Some(check);
            }
            new.channel_id = channel.map(ChannelId::new);
            if let Some(approval) = approval {
                new.approval_level = approval.into();
            }
            new.enabled = !disabled;
            if let Some(grace) = grace_minutes {
                new.missed_run_grace_minutes = grace;
            }
            let automation = client.create_automation(&new).await?;
            println!("Created automation {}.", automation.id);
            if let Some(next) = automation.next_run_at {
                println!("  next run: {next}");
            }
        }
        AutomationCommands::Show { id } => {
            let id = AutomationId::new(id);
            let automation = client
                .get_automation(&id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("automation '{id}' was not found"))?;
            println!("{automation:#?}");
        }
        AutomationCommands::Toggle { id, disable } => {
            let id = AutomationId::new(id);
            let automation = client
                .update_automation(
                    &id,
                    &AutomationUpdate {
                        enabled: Some(!disable),
                        ..AutomationUpdate::default()
                    },
                )
                .await?;
            println!(
                "Automation {} is now {}.",
                automation.id,
                if automation.enabled {
                    "enabled"
                } else {
                    "paused"
                }
            );
        }
        AutomationCommands::Remove { id } => {
            let id = AutomationId::new(id);
            client.delete_automation(&id).await?;
            println!("Deleted automation {id}.");
        }
        AutomationCommands::Runs { id, limit } => {
            let id = AutomationId::new(id);
            let runs = client.list_automation_runs(&id, limit).await?;
            if runs.is_empty() {
                println!("No runs yet.");
                return Ok(());
            }
            println!("Runs of {id}:");
            for run in runs {
                println!(
                    "  {}  {}  {}  for {}{}{}",
                    run.id,
                    run.trigger.as_str(),
                    run.outcome.as_str(),
                    run.scheduled_for,
                    run.task_id
                        .as_ref()
                        .map(|task| format!("  task {task}"))
                        .unwrap_or_default(),
                    run.detail
                        .as_ref()
                        .map(|detail| format!("  — {detail}"))
                        .unwrap_or_default()
                );
            }
        }
        AutomationCommands::RunNow { id, dry_run } => {
            let id = AutomationId::new(id);
            let sandbox = Arc::new(SubprocessSandbox::default());
            let mut tools = ToolRegistry::new();
            tools.register(Arc::new(CodeExecutionTool::new(sandbox)));
            tools.register(Arc::new(ReadFileTool::new(None)));
            tools.register(Arc::new(WriteFileTool::new(None)));
            let llm: Arc<dyn LlmProvider> = if dry_run || settings.base_url.is_none() {
                println!("Note: running the automation with the offline MockLlmProvider.");
                Arc::new(MockLlmProvider::echo())
            } else {
                let url = settings
                    .base_url
                    .clone()
                    .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
                Arc::new(OpenAiCompatibleProvider::new(url, None))
            };
            client.set_automation_runtime(LocalAutomationRuntime {
                llm,
                tools,
                model: settings.model.clone(),
                use_model_permissions: false,
                precheck_dir: settings.db.parent().map(|dir| dir.to_path_buf()),
            });
            let run = client.run_automation_now(&id).await?;
            println!("Run {}: {}", run.id, run.outcome.as_str());
            if let Some(detail) = run.detail {
                println!("  {detail}");
            }
            if let Some(task) = run.task_id {
                println!("  task: {task}");
            }
        }
    }
    Ok(())
}

/// Run one channel turn for the agents a message mentions.
async fn reply_to_mentions(
    client: &LocalClient,
    message: &ChannelMessage,
    settings: &Settings,
    api_key: Option<String>,
    dry_run: bool,
) -> anyhow::Result<()> {
    let sandbox = Arc::new(SubprocessSandbox::default());
    let mut tools = ToolRegistry::new();
    tools.register(Arc::new(CodeExecutionTool::new(sandbox)));
    tools.register(Arc::new(ReadFileTool::new(None)));
    tools.register(Arc::new(WriteFileTool::new(None)));

    let use_model_permissions = !dry_run && (api_key.is_some() || settings.base_url.is_some());
    let llm: Arc<dyn LlmProvider> = if dry_run || (api_key.is_none() && settings.base_url.is_none())
    {
        println!("Note: replying with the offline MockLlmProvider.");
        Arc::new(MockLlmProvider::echo())
    } else {
        let url = settings
            .base_url
            .clone()
            .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
        Arc::new(OpenAiCompatibleProvider::new(url, api_key))
    };

    let report = client
        .reply_to_mentions(
            &message.channel_id,
            message,
            llm,
            tools,
            &settings.model,
            ChannelTurnOptions {
                approval_level: settings.approval.into(),
                max_concurrency: settings.concurrency,
                use_model_permissions,
                // A CLI approval waits at the terminal, which is faster than an
                // IM card; the service default is right for it.
                approval_timeout: None,
                platform_context: None,
                // The terminal is the reader; a bridged channel overrides this
                // inside the service (ADR-0074).
                where_from: WhereFrom::Desktop,
                participant_capacity: Vec::new(),
            },
        )
        .await?;

    if report.is_empty() {
        match report.route.map(|route| route.as_str()) {
            Some("silent") => {
                println!("No participant answered; no default responder is configured.")
            }
            Some("unmatched") => println!("No participant matched the mentioned names."),
            _ => println!("No agent was mentioned; nothing to answer."),
        }
        return Ok(());
    }
    println!(
        "{} agent(s) answered in channel {}.",
        report.agents.len(),
        message.channel_id
    );
    if let Some(route) = report.route {
        println!(
            "  route: {} · {} replied, {} failed, {} skipped",
            route.as_str(),
            report.replied.len(),
            report.failed.len(),
            report.skipped.len()
        );
    }
    for name in &report.unknown_mentions {
        println!("  no agent matched @{name}");
    }

    list_messages(client, &message.channel_id.0, 20).await?;
    Ok(())
}

fn sender_label(sender: &Sender) -> String {
    match sender {
        Sender::User(id) => format!("user:{id}"),
        Sender::Agent(id) => format!("agent:{id}"),
        Sender::System => "system".to_string(),
    }
}

async fn list_messages(client: &LocalClient, channel: &str, limit: u32) -> anyhow::Result<()> {
    let channel_id = ChannelId::new(channel);
    let messages = client.list_messages(&channel_id, limit).await?;
    if messages.is_empty() {
        println!("No messages in channel {channel_id}.");
        return Ok(());
    }

    for message in messages {
        let thread = message
            .thread_id
            .as_deref()
            .map(|thread| format!(" (thread {thread})"))
            .unwrap_or_default();
        println!(
            "[{}] {}{}: {}",
            message.created_at.to_rfc3339(),
            sender_label(&message.sender),
            thread,
            message.content
        );
    }
    Ok(())
}

async fn post_message(
    client: &LocalClient,
    channel: &str,
    content: &str,
    thread: Option<&str>,
) -> anyhow::Result<ChannelMessage> {
    let channel_id = require_channel(client, channel).await?;
    let message = match thread {
        Some(thread) => {
            client
                .post_thread_message(&channel_id, content, thread)
                .await?
        }
        None => client.post_message(&channel_id, content).await?,
    };
    println!("Posted message {} to channel {}.", message.id, channel_id);
    Ok(message)
}

async fn run_crew(
    task_prompt: String,
    settings: Settings,
    api_key: Option<String>,
    dry_run: bool,
    channel: Option<String>,
) -> anyhow::Result<()> {
    let client = Arc::new(LocalClient::open(&settings.db).await?);
    let session = client.session().await?;
    let channel_id = match channel {
        Some(channel) => Some(require_channel(&client, &channel).await?),
        None => None,
    };

    println!("\n╔══════════════════════════════════════════════════════════════╗");
    println!("║       🐄 CowBot Multi-Agent Collaboration Platform       ║");
    println!("╚══════════════════════════════════════════════════════════════╝\n");
    println!("Objective: {}\n", task_prompt);
    println!("Database:  {}", settings.db.display());
    println!("Workspace: {}\n", session.workspace.name);

    let mut rx = client.subscribe();
    let approval_client = Arc::clone(&client);

    // Print live events and prompt for approvals while the crew runs.
    let listener = tokio::spawn(async move {
        let mut stdin = BufReader::new(tokio::io::stdin()).lines();

        while let Some(event) = rx.recv().await {
            match event.payload {
                EventPayload::TaskCreated(t) => {
                    println!("[TASK CREATED] {}", t.description);
                }
                EventPayload::TaskAssigned {
                    task_id: _,
                    agent_id,
                } => {
                    println!("[ASSIGNED] -> Agent '{}'", agent_id);
                }
                EventPayload::AgentThought { agent_id, thought } => {
                    println!("\n💭 [{}] Thought:\n{}", agent_id, thought.trim());
                }
                EventPayload::ToolCallRequested {
                    agent_id,
                    task_id: _,
                    call,
                } => {
                    println!(
                        "\n🔧 [{}] Tool Call: {} (args: {})",
                        agent_id, call.name, call.arguments
                    );
                }
                EventPayload::ToolCallExecuted {
                    agent_id,
                    task_id: _,
                    result,
                } => {
                    let status = if result.success { "SUCCESS" } else { "FAILED" };
                    println!(
                        "⚡ [{}] Tool Result [{}]:\n{}",
                        agent_id,
                        status,
                        result.output.trim()
                    );
                }
                EventPayload::TaskCompleted { task_id: _, output } => {
                    println!("\n✅ [TASK COMPLETED]\n{}\n", output.trim());
                }
                EventPayload::TaskFailed { task_id: _, error } => {
                    println!("\n❌ [TASK FAILED]: {}", error);
                }
                EventPayload::ApprovalRequested {
                    approval,
                    risk,
                    reason,
                    ..
                } => {
                    println!("\n🔐 Approval required: {}", reason);
                    println!(
                        "   risk: {}, tool call: {}, task: {}",
                        risk.as_str(),
                        approval.tool_call_id,
                        approval.task_id
                    );
                    let approved = prompt_approval(&mut stdin).await;
                    match approval_client
                        .decide_approval(&approval.id, approved)
                        .await
                    {
                        Ok(_) => println!(
                            "   decision: {}\n",
                            if approved { "approved" } else { "rejected" }
                        ),
                        Err(err) => eprintln!("Failed to record approval decision: {err}"),
                    }
                }
                _ => {}
            }
        }
    });

    // Initialize Sandbox & Tools
    let sandbox = Arc::new(SubprocessSandbox::default());
    let mut tools = ToolRegistry::new();
    tools.register(Arc::new(CodeExecutionTool::new(sandbox)));
    tools.register(Arc::new(ReadFileTool::new(None)));
    tools.register(Arc::new(WriteFileTool::new(None)));

    // Initialize LLM Provider
    let use_model_permissions = !dry_run && (api_key.is_some() || settings.base_url.is_some());
    let llm: Arc<dyn LlmProvider> = if dry_run || (api_key.is_none() && settings.base_url.is_none())
    {
        println!("Note: Running in dry-run mode using MockLlmProvider.");
        println!("      Set OPENAI_API_KEY or --base-url to use a live LLM endpoint.\n");
        Arc::new(MockLlmProvider::echo())
    } else {
        let url = settings
            .base_url
            .clone()
            .unwrap_or_else(|| "https://api.openai.com/v1".to_string());
        Arc::new(OpenAiCompatibleProvider::new(url, api_key))
    };

    // Assemble Crew (Planner + Coder + Reviewer)
    let planner_profile = StandardRoles::planner();
    let planner_id = planner_profile.id.clone();
    let planner = AgentInstance::new(planner_profile, llm.clone(), tools.clone(), &settings.model);

    let coder_profile = StandardRoles::coder();
    let coder_id = coder_profile.id.clone();
    let coder = AgentInstance::new(coder_profile, llm.clone(), tools.clone(), &settings.model);

    let reviewer_profile = StandardRoles::reviewer();
    let reviewer_id = reviewer_profile.id.clone();
    let reviewer = AgentInstance::new(
        reviewer_profile,
        llm.clone(),
        tools.clone(),
        &settings.model,
    );

    let mut crew = Crew::new();
    crew.add_agent(planner);
    crew.add_agent(coder);
    crew.add_agent(reviewer);

    // Build Task Pipeline
    let plan_task = Task::new(
        format!(
            "Analyze objective and formulate architecture plan: {}",
            task_prompt
        ),
        "A clear, step-by-step implementation and verification plan.",
    )
    .assign_to(planner_id);
    let plan_id = plan_task.id.clone();

    let code_task = Task::new(
        "Execute code implementation and verify functionality in the sandbox.",
        "Working source code and sandbox execution results.",
    )
    .assign_to(coder_id)
    .with_context_task(plan_id.clone());
    let code_id = code_task.id.clone();

    let review_task = Task::new(
        "Review implementation, tests, and diffs for correctness and edge cases.",
        "Comprehensive review findings and final approval status.",
    )
    .assign_to(reviewer_id)
    .with_context_task(code_id);

    crew.add_task(plan_task);
    crew.add_task(code_task);
    crew.add_task(review_task);

    // Execute through the local client so tasks, assignments, runs, tool
    // calls, approvals, and audit records are persisted.
    let results = client
        .run_crew_with_options(
            &mut crew,
            CrewRunOptions {
                approval_level: settings.approval.into(),
                channel_id,
                max_concurrency: settings.concurrency,
                use_model_permissions,
                capture_plan_task: None,
                approval_timeout: None,
            },
        )
        .await?;
    listener.abort();

    println!("\n╔══════════════════════════════════════════════════════════════╗");
    println!("║                    Execution Summary                         ║");
    println!("╚══════════════════════════════════════════════════════════════╝");
    for (task_id, output) in results {
        println!("\nTask ID: {}\nDeliverable:\n{}", task_id, output);
    }
    println!("\nHistory persisted to {}.", settings.db.display());

    Ok(())
}

async fn prompt_approval<R>(lines: &mut Lines<R>) -> bool
where
    R: AsyncBufRead + Unpin,
{
    loop {
        println!("Approve this tool call? [y/N]");
        match lines.next_line().await {
            Ok(Some(line)) => match line.trim().to_lowercase().as_str() {
                "y" | "yes" => return true,
                "n" | "no" | "" => return false,
                _ => println!("Please answer y or n."),
            },
            _ => return false,
        }
    }
}

async fn inspect_tools() -> anyhow::Result<()> {
    let sandbox = Arc::new(SubprocessSandbox::default());
    let mut registry = ToolRegistry::new();
    registry.register(Arc::new(CodeExecutionTool::new(sandbox.clone())));
    registry.register(Arc::new(ReadFileTool::new(None)));
    registry.register(Arc::new(WriteFileTool::new(None)));

    println!("\nAvailable CowBot Tools:\n");
    for def in registry.definitions() {
        println!("* {} - {}", def.name, def.description);
        println!("  Schema: {}\n", def.parameters);
    }

    println!("Testing Subprocess Sandbox execution...");
    let cmd = "echo Sandbox Active";
    let res = sandbox.execute(cmd, None, 5).await?;
    println!("Sandbox Test Exit Code: {:?}", res.exit_code);
    println!("Sandbox Test Output: {}", res.stdout.trim());

    Ok(())
}
