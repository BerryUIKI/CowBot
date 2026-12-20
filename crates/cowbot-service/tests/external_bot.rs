//! End-to-end tests for importing another bot application's folder
//! (ADR-0094).
//!
//! Fixtures are built in a temporary folder, so nothing here touches the
//! network or a live bot. Each test drives the same `ExternalBotService` the
//! desktop and CLI use.

use std::fs;
use std::path::PathBuf;

use cowbot_bus::EventBus;
use cowbot_core::approval::ApprovalLevel;
use cowbot_core::external_bot::{
    ExternalBotImportResult, ExternalBotItemKind, ExternalBotPlan, ExternalBotReason,
};
use cowbot_core::identity::WorkspaceId;
use cowbot_core::integration::IntegrationKind;
use cowbot_core::memory::MemorySource;
use cowbot_service::{bootstrap_local_named, ExternalBotService};
use cowbot_store::Store;

const ACTOR: &str = "local-owner";

struct Fixture {
    _temp: tempfile::TempDir,
    folder: PathBuf,
    store: Store,
    workspace_id: WorkspaceId,
    service: ExternalBotService,
}

impl Fixture {
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("atlas-bot");
        fs::create_dir_all(&folder).unwrap();
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let context = bootstrap_local_named(&store, "Local Owner", "Team")
            .await
            .unwrap();
        let service = ExternalBotService::new(
            store.clone(),
            EventBus::default_bus(),
            context.workspace.id.clone(),
        );
        Self {
            _temp: temp,
            folder,
            store,
            workspace_id: context.workspace.id,
            service,
        }
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.folder.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    async fn plan(&self) -> ExternalBotPlan {
        self.service.plan(&self.folder).await.unwrap()
    }

    async fn apply(&self) -> ExternalBotImportResult {
        self.service.apply(&self.folder, ACTOR).await.unwrap()
    }
}

fn sample_bot(fixture: &Fixture) {
    fixture.write(
        "persona.md",
        "---\nname: Atlas\nrole: Release manager\ngoal: Ship calmly\n---\nAtlas keeps releases calm.\napi_key = sk-live-should-be-dropped\nPrefer small batches.\n",
    );
    fixture.write(
        "MEMORY.md",
        "# Notes\n- Deploy on Fridays after 14:00.\n- Never skip the changelog.\n\nUse short status updates.\n",
    );
    fixture.write(
        "skills/release-notes/SKILL.md",
        "# Release notes\nSummarize merged pull requests in one paragraph.\n",
    );
    fixture.write(
        "schedules.json",
        r#"[
          {"name": "Nightly triage", "prompt": "Triage open issues", "schedule": "FREQ=DAILY;BYHOUR=9;BYMINUTE=0", "timezone": "Europe/Stockholm"},
          {"name": "Slack ping", "prompt": "Answer mentions", "event": {"kind": "mention", "platform": "slack"}}
        ]"#,
    );
    fixture.write(
        "abilities.yaml",
        "abilities:\n  - name: Slack replies\n    platform: slack\n    requires:\n      SLACK_BOT_TOKEN: xoxb-secret\n    description: Mirror answers into Slack\n",
    );
    fixture.write(".env", "OPENAI_API_KEY=sk-should-never-be-read\n");
    fixture.write("auth.json", "{\"token\":\"secret\"}\n");
    fixture.write("sessions/state.json", "{\"cookie\":\"secret\"}\n");
    fixture.write("bot.sqlite", "not a real database\n");
    fixture.write("config.yaml", "model: other-bot\n");
    fixture.write("history.json", "[]\n");
    fixture.write("avatar.png", "binary");
}

#[tokio::test]
async fn plan_groups_everything_without_writing() {
    let fixture = Fixture::new().await;
    sample_bot(&fixture);

    let plan = fixture.plan().await;

    assert_eq!(plan.bot_name, "Atlas");
    assert!(!plan.existing_import);
    assert_eq!(plan.files_scanned, 12);
    assert_eq!(plan.secret_lines_dropped, 1);

    let kinds: Vec<ExternalBotItemKind> = plan.comes_over.iter().map(|item| item.kind).collect();
    assert!(kinds.contains(&ExternalBotItemKind::Agent));
    assert!(kinds.contains(&ExternalBotItemKind::Memory));
    assert!(kinds.contains(&ExternalBotItemKind::Skill));
    assert_eq!(
        plan.comes_over
            .iter()
            .filter(|item| item.kind == ExternalBotItemKind::Automation)
            .count(),
        2
    );
    let memory_item = plan
        .comes_over
        .iter()
        .find(|item| item.kind == ExternalBotItemKind::Memory)
        .unwrap();
    assert_eq!(memory_item.name, "MEMORY.md");
    // "# Notes" is a paragraph of its own, plus two bullets and a closing line.
    assert_eq!(memory_item.count, Some(4));
    assert!(plan.changes.is_empty());

    let skipped_reasons: Vec<ExternalBotReason> = plan
        .stays_behind
        .iter()
        .filter_map(|item| item.reason)
        .collect();
    for reason in [
        ExternalBotReason::KeyFile,
        ExternalBotReason::LoginFile,
        ExternalBotReason::SessionFile,
        ExternalBotReason::DatabaseFile,
        ExternalBotReason::ConfigFile,
        ExternalBotReason::HistoryFile,
        ExternalBotReason::UnsupportedFile,
        ExternalBotReason::SecretLinesDropped,
    ] {
        assert!(skipped_reasons.contains(&reason), "missing {reason:?}");
    }
    assert!(plan.stays_behind.iter().any(|item| item.reason
        == Some(ExternalBotReason::NeedsReconnect)
        && item.name == "Slack replies"));

    let reconnect_names: Vec<&str> = plan
        .reconnect
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert!(reconnect_names.contains(&"Slack replies"));
    let slack_reconnect = plan
        .reconnect
        .iter()
        .find(|item| item.name == "Slack replies")
        .unwrap();
    assert_eq!(slack_reconnect.platform, Some(IntegrationKind::Slack));
    assert_eq!(
        slack_reconnect.requires,
        vec!["SLACK_BOT_TOKEN".to_string()]
    );
    assert!(!slack_reconnect.detail.contains("xoxb-secret"));

    // The preview wrote nothing.
    assert!(fixture
        .store
        .list_agents(&fixture.workspace_id)
        .await
        .unwrap()
        .is_empty());
    assert!(fixture
        .store
        .list_all_memory_entries(&fixture.workspace_id)
        .await
        .unwrap()
        .is_empty());
    assert!(fixture
        .store
        .list_automations(&fixture.workspace_id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn confirmed_import_writes_paused_automations_and_drops_secrets() {
    let fixture = Fixture::new().await;
    sample_bot(&fixture);

    let result = fixture.apply().await;

    assert_eq!(result.created, 8);
    let agents = fixture
        .store
        .list_agents(&fixture.workspace_id)
        .await
        .unwrap();
    assert_eq!(agents.len(), 1);
    let agent = &agents[0];
    assert_eq!(agent.name, "Atlas");
    assert_eq!(agent.role, "Release manager");
    assert_eq!(agent.goal, "Ship calmly");
    assert!(agent.backstory.contains("Atlas keeps releases calm."));
    assert!(!agent.backstory.contains("sk-live-should-be-dropped"));
    assert!(agent.tools.is_empty());
    assert_eq!(agent.max_iterations, 15);

    // The persona's direct conversation exists so the contact appears at once.
    let channels = fixture
        .store
        .list_channels(&fixture.workspace_id)
        .await
        .unwrap();
    assert!(channels
        .iter()
        .any(|channel| channel.agent_id.as_ref() == Some(&agent.id)));

    let entries = fixture
        .store
        .list_all_memory_entries(&fixture.workspace_id)
        .await
        .unwrap();
    assert_eq!(entries.len(), 5);
    assert!(entries
        .iter()
        .all(|entry| entry.source == MemorySource::Imported));
    assert!(entries.iter().all(|entry| entry.channel_id.is_none()));
    assert!(entries
        .iter()
        .all(|entry| entry.agent_id.as_ref() == Some(&agent.id)));
    assert!(entries
        .iter()
        .all(|entry| !entry.content.contains("sk-live")));
    let bullets: Vec<&str> = entries
        .iter()
        .map(|entry| entry.content.as_str())
        .filter(|content| {
            content.starts_with("Deploy on Fridays") || content.starts_with("Never skip")
        })
        .collect();
    assert_eq!(bullets.len(), 2);
    let skill = entries
        .iter()
        .find(|entry| entry.content.starts_with("Skill: release-notes"))
        .expect("skill entry");
    assert!(skill.pinned);
    assert!(skill
        .source_ref
        .as_deref()
        .unwrap()
        .starts_with("external-bot:"));

    let automations = fixture
        .store
        .list_automations(&fixture.workspace_id)
        .await
        .unwrap();
    assert_eq!(automations.len(), 2);
    assert!(automations.iter().all(|automation| !automation.enabled));
    assert!(automations
        .iter()
        .all(|automation| automation.approval_level == ApprovalLevel::Ask));
    assert!(automations
        .iter()
        .all(|automation| automation.assignee == agent.id));
    assert!(automations
        .iter()
        .all(|automation| automation.channel_id.is_none()));
    let nightly = automations
        .iter()
        .find(|automation| automation.name == "Nightly triage")
        .unwrap();
    let schedule = nightly.schedule.as_ref().unwrap();
    assert_eq!(schedule.expression, "FREQ=DAILY;BYHOUR=9;BYMINUTE=0");
    assert_eq!(schedule.timezone, "Europe/Stockholm");

    // No credential from the skipped files or dropped line reached storage.
    let stored = format!(
        "{:?}",
        fixture
            .store
            .list_automations(&fixture.workspace_id)
            .await
            .unwrap()
    );
    assert!(!stored.contains("xoxb-secret"));
    assert!(!stored.contains("sk-live"));

    // The audit trail records the import.
    let audit = fixture
        .store
        .list_audit_events(&fixture.workspace_id, 10)
        .await
        .unwrap();
    assert!(audit
        .iter()
        .any(|event| event.action == "external_bot.imported"));
}

#[tokio::test]
async fn rerunning_an_import_offers_update_and_keeps_user_edits() {
    let fixture = Fixture::new().await;
    sample_bot(&fixture);
    let first = fixture.apply().await;
    assert!(first.created > 0);

    // A second run without source changes finds nothing to do.
    let plan = fixture.plan().await;
    assert!(plan.existing_import);
    assert!(plan.comes_over.is_empty());
    assert!(plan.changes.is_empty());
    assert!(plan
        .stays_behind
        .iter()
        .any(|item| item.reason == Some(ExternalBotReason::Unchanged)
            && item.kind == ExternalBotItemKind::Agent));
    let second = fixture.apply().await;
    assert_eq!(second.created, 0);
    assert_eq!(second.updated, 0);

    // The user edits one memory entry and deletes the automation.
    let entries = fixture
        .store
        .list_all_memory_entries(&fixture.workspace_id)
        .await
        .unwrap();
    let edited = entries
        .iter()
        .find(|entry| entry.content.starts_with("Use short status updates"))
        .unwrap()
        .clone();
    let mut edited_next = edited.clone();
    edited_next.content = "Use status updates shorter than three lines.".to_string();
    edited_next.recount();
    fixture
        .store
        .update_memory_entry(&edited_next)
        .await
        .unwrap();
    let automations = fixture
        .store
        .list_automations(&fixture.workspace_id)
        .await
        .unwrap();
    // Keep the deleted automation in the plan's user-edited group by making
    // the source change too: an unedited deletion is also kept, but then the
    // schedule would not appear under changes.
    let deleted = automations
        .iter()
        .find(|automation| automation.name == "Slack ping")
        .unwrap()
        .id
        .clone();
    fixture.store.delete_automation(&deleted).await.unwrap();

    // The source changes: persona goal, one memory bullet, schedule prompt,
    // and a new memory note.
    fixture.write(
        "persona.md",
        "---\nname: Atlas\nrole: Release manager\ngoal: Ship safely and calmly\n---\nAtlas keeps releases calm.\nPrefer small batches.\n",
    );
    fixture.write(
        "MEMORY.md",
        "# Notes\n- Deploy on Fridays after 15:00.\n- Never skip the changelog.\n\nUse short status updates.\n",
    );
    fixture.write("memory/extra.md", "The team meets on Mondays.\n");
    let schedules = r#"[
      {"name": "Nightly triage", "prompt": "Triage open issues every night", "schedule": "FREQ=DAILY;BYHOUR=9;BYMINUTE=0", "timezone": "Europe/Stockholm"},
      {"name": "Slack ping", "prompt": "Answer mentions", "event": {"kind": "mention", "platform": "slack"}}
    ]"#;
    fixture.write("schedules.json", schedules);

    let plan = fixture.plan().await;
    assert!(plan.existing_import);
    assert!(plan
        .comes_over
        .iter()
        .all(|item| item.source == "memory/extra.md"));
    let changed_kinds: Vec<(ExternalBotItemKind, Option<u32>)> = plan
        .changes
        .iter()
        .map(|item| (item.kind, item.count))
        .collect();
    assert!(changed_kinds.contains(&(ExternalBotItemKind::Agent, None)));
    assert!(changed_kinds
        .iter()
        .any(|(kind, count)| *kind == ExternalBotItemKind::Memory && *count == Some(1)));
    assert!(changed_kinds
        .iter()
        .any(|(kind, _)| *kind == ExternalBotItemKind::Automation));
    assert!(plan
        .stays_behind
        .iter()
        .any(|item| item.reason == Some(ExternalBotReason::UserEdited)
            && item.kind == ExternalBotItemKind::Memory
            && item.count == Some(1)));
    assert!(plan
        .stays_behind
        .iter()
        .any(|item| item.reason == Some(ExternalBotReason::UserEdited)
            && item.kind == ExternalBotItemKind::Automation
            && item.name == "Slack ping"));

    let result = fixture.apply().await;
    assert!(result.updated >= 3);
    assert_eq!(result.kept, 2);
    assert_eq!(result.automations_paused, 0);

    let agent = fixture
        .store
        .list_agents(&fixture.workspace_id)
        .await
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(agent.goal, "Ship safely and calmly");
    assert_eq!(agent.name, "Atlas");

    let entries = fixture
        .store
        .list_all_memory_entries(&fixture.workspace_id)
        .await
        .unwrap();
    // The user's edited entry stays; the changed source bullet updates; the
    // new file adds its entry; the deleted automation is not recreated.
    assert!(entries
        .iter()
        .any(|entry| entry.content == "Use status updates shorter than three lines."));
    assert!(!entries
        .iter()
        .any(|entry| entry.content.starts_with("Use short status updates.")));
    assert!(entries
        .iter()
        .any(|entry| entry.content == "Deploy on Fridays after 15:00."));
    assert!(!entries
        .iter()
        .any(|entry| entry.content == "Deploy on Fridays after 14:00."));
    assert!(entries
        .iter()
        .any(|entry| entry.content == "The team meets on Mondays."));
    let automations = fixture
        .store
        .list_automations(&fixture.workspace_id)
        .await
        .unwrap();
    assert_eq!(automations.len(), 1);
    assert_eq!(automations[0].name, "Nightly triage");
    assert_eq!(automations[0].prompt, "Triage open issues every night");
    assert!(!automations[0].enabled);
}

#[tokio::test]
async fn invalid_entries_and_unknown_assignees_stay_behind() {
    let fixture = Fixture::new().await;
    fixture.write(
        "persona.md",
        "---\nname: Solo\nrole: Helper\n---\nSolo helps.\n",
    );
    fixture.write(
        "schedules.json",
        r#"[
          {"name": "No trigger", "prompt": "Do something"},
          {"name": "Unknown assignee", "prompt": "Do it", "schedule": "FREQ=DAILY;BYHOUR=9;BYMINUTE=0", "assignee": "Nobody"},
          {"name": "Bad platform", "prompt": "Answer", "event": {"kind": "mention", "platform": "minecraft"}},
          {"name": "Good", "prompt": "Check things", "schedule": "hourly"}
        ]"#,
    );
    fixture.write(
        "routines/broken.yaml",
        "schedules: [this is not valid: yaml: {{]\n",
    );
    fixture.write(
        "abilities.json",
        r#"[{"name": "Mailbox", "requires": ["IMAP_PASSWORD"]}, {"platform": "slack"}]"#,
    );

    let plan = fixture.plan().await;
    assert!(plan.comes_over.iter().any(|item| item.name == "Solo"));
    assert!(plan.comes_over.iter().any(|item| item.name == "Good"));
    let reasons: Vec<(String, ExternalBotReason)> = plan
        .stays_behind
        .iter()
        .filter_map(|item| item.reason.map(|reason| (item.name.clone(), reason)))
        .collect();
    assert!(reasons
        .iter()
        .any(|(name, reason)| name == "No trigger" && *reason == ExternalBotReason::InvalidEntry));
    assert!(reasons.iter().any(
        |(name, reason)| name == "Unknown assignee" && *reason == ExternalBotReason::NoAssignee
    ));
    assert!(
        reasons
            .iter()
            .any(|(name, reason)| name == "Bad platform"
                && *reason == ExternalBotReason::InvalidEntry)
    );
    assert!(plan
        .stays_behind
        .iter()
        .any(|item| item.source == "routines/broken.yaml"
            && item.reason == Some(ExternalBotReason::InvalidEntry)));
    assert!(reasons
        .iter()
        .any(|(name, reason)| name == "Mailbox" && *reason == ExternalBotReason::NeedsReconnect));
    assert!(reasons
        .iter()
        .any(|(name, reason)| name == "Ability 2" && *reason == ExternalBotReason::InvalidEntry));
    assert!(plan
        .reconnect
        .iter()
        .any(|item| item.name == "Mailbox" && item.platform.is_none()));

    let result = fixture.apply().await;
    assert_eq!(result.created, 2);
    assert_eq!(result.automations_paused, 1);
    let automations = fixture
        .store
        .list_automations(&fixture.workspace_id)
        .await
        .unwrap();
    assert_eq!(automations.len(), 1);
    assert_eq!(automations[0].name, "Good");
    assert!(!automations[0].enabled);

    // The reconnect list still names the Mailbox ability after apply.
    assert!(result
        .reconnect
        .iter()
        .any(|item| item.name == "Mailbox" && item.platform.is_none()));
}
