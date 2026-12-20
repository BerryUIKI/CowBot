use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use cowbot_bus::bus::RecordingBus;
use cowbot_core::event::EventPayload;
use cowbot_core::identity::WorkspaceId;
use cowbot_core::task::Task;
use cowbot_core::worktree::WorktreeStatus;
use cowbot_service::{bootstrap_local, slug_for, WorktreeService};
use cowbot_store::Store;

async fn test_store() -> Store {
    let store = Store::connect_in_memory().await.unwrap();
    store.migrate().await.unwrap();
    store
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_repo(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["config", "user.email", "test@example.com"]);
    git(&repo, &["config", "user.name", "Test"]);
    // A developer machine may sign every commit with a hardware-backed key.
    // This repository is a throwaway inside a temp directory, and nobody reads
    // its signature: asking for one makes the test depend on a key that can
    // time out or be denied, which is a failure with nothing to do with
    // worktrees.
    git(&repo, &["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("README.md"), "initial\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "initial"]);
    repo
}

async fn setup() -> (
    Store,
    RecordingBus,
    WorktreeService,
    WorkspaceId,
    PathBuf,
    tempfile::TempDir,
) {
    let store = test_store().await;
    let context = bootstrap_local(&store).await.unwrap();
    let recorder = RecordingBus::new();
    let service = WorktreeService::new(store.clone(), recorder.bus().clone());
    let temp = tempfile::tempdir().unwrap();
    let repo = init_repo(temp.path());
    (store, recorder, service, context.workspace.id, repo, temp)
}

async fn make_task(store: &Store, workspace_id: &WorkspaceId, description: &str) -> Task {
    let task = Task::new(description, "A verified change");
    store.create_task(workspace_id, None, &task).await.unwrap();
    task
}

#[tokio::test]
async fn worktree_lifecycle_creates_inspects_and_discards() {
    let (store, recorder, service, workspace_id, repo, _temp) = setup().await;
    let repo = repo.canonicalize().unwrap();
    let task = make_task(&store, &workspace_id, "Fix the login form").await;

    let requested = service
        .request(&task.id, "project-1", repo.to_str().unwrap(), "main")
        .await
        .unwrap();
    assert_eq!(requested.status, WorktreeStatus::Requested);
    assert!(requested.branch.is_empty());

    let ready = service.prepare(&task.id).await.unwrap();
    assert_eq!(ready.status, WorktreeStatus::Ready);
    assert!(ready.branch.starts_with("cowbot/fix-the-login-form-"));
    let worktree = PathBuf::from(&ready.worktree_path);
    assert!(worktree.is_dir());
    assert_eq!(
        worktree.file_name().unwrap().to_str().unwrap(),
        ready.branch.trim_start_matches("cowbot/")
    );
    assert!(worktree.starts_with(&repo));
    assert!(worktree.starts_with(repo.join(".cowbot").join("worktrees")));
    let exclude = fs::read_to_string(repo.join(".git").join("info").join("exclude")).unwrap();
    assert!(
        exclude.lines().any(|line| line.trim() == ".cowbot/"),
        "exclude file: {exclude}"
    );

    // Preparing an existing ready worktree is idempotent.
    let again = service.prepare(&task.id).await.unwrap();
    assert_eq!(again.branch, ready.branch);
    assert_eq!(again.worktree_path, ready.worktree_path);

    fs::write(worktree.join("README.md"), "changed\n").unwrap();
    fs::write(worktree.join("new.txt"), "new file\n").unwrap();
    let diff = service.diff(&task.id).await.unwrap();
    assert!(diff.status.contains("README.md"), "{}", diff.status);
    assert!(diff.status.contains("new.txt"), "{}", diff.status);
    assert!(diff.stat.contains("README.md"), "{}", diff.stat);
    assert!(diff.patch.contains("+changed"), "{}", diff.patch);
    assert!(!diff.truncated);

    let removed = service.discard(&task.id).await.unwrap();
    assert_eq!(removed.status, WorktreeStatus::Removed);
    assert!(!worktree.exists());
    let branches = git(&repo, &["branch", "--list", &ready.branch]);
    assert!(branches.is_empty(), "branch still exists: {branches}");
    assert!(service.discard(&task.id).await.unwrap().status == WorktreeStatus::Removed);

    let statuses = recorder
        .events()
        .iter()
        .filter_map(|event| match &event.payload {
            EventPayload::WorktreeUpdated {
                task_id, status, ..
            } if task_id == &task.id => Some(*status),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        vec![
            WorktreeStatus::Requested,
            WorktreeStatus::Ready,
            WorktreeStatus::Removed
        ]
    );
}

#[tokio::test]
async fn worktree_prepare_reports_actionable_errors() {
    let (store, _bus, service, workspace_id, repo, _temp) = setup().await;

    let task = make_task(&store, &workspace_id, "Plain folder").await;
    let plain = repo.parent().unwrap().join("plain");
    fs::create_dir_all(&plain).unwrap();
    service
        .request(&task.id, "project-1", plain.to_str().unwrap(), "main")
        .await
        .unwrap();
    let error = service.prepare(&task.id).await.unwrap_err().to_string();
    assert!(error.contains("not a git repository"), "{error}");

    let task = make_task(&store, &workspace_id, "Unknown base").await;
    service
        .request(
            &task.id,
            "project-1",
            repo.to_str().unwrap(),
            "missing-branch",
        )
        .await
        .unwrap();
    let error = service.prepare(&task.id).await.unwrap_err().to_string();
    assert!(
        error.contains("base branch 'missing-branch' does not exist"),
        "{error}"
    );
    assert!(error.contains("main"), "{error}");
}

#[tokio::test]
async fn missing_worktrees_are_reconciled_and_can_be_discarded() {
    let (store, _bus, service, workspace_id, repo, _temp) = setup().await;
    let task = make_task(&store, &workspace_id, "Vanishing worktree").await;
    service
        .request(&task.id, "project-1", repo.to_str().unwrap(), "main")
        .await
        .unwrap();
    let ready = service.prepare(&task.id).await.unwrap();

    fs::remove_dir_all(&ready.worktree_path).unwrap();
    let changed = service.reconcile().await.unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].status, WorktreeStatus::Missing);
    assert_eq!(
        service.get(&task.id).await.unwrap().unwrap().status,
        WorktreeStatus::Missing
    );

    let removed = service.discard(&task.id).await.unwrap();
    assert_eq!(removed.status, WorktreeStatus::Removed);
    let branches = git(&repo, &["branch", "--list", &ready.branch]);
    assert!(branches.is_empty(), "branch still exists: {branches}");
}

#[tokio::test]
async fn slugs_are_bounded_and_unique_per_task() {
    let task = Task::new(
        "Fix: the LOGIN form! (again) and again and again and again",
        "A fix",
    );
    let slug = slug_for(&task);
    assert!(slug.starts_with("fix-the-login-form-again-and"), "{slug}");
    assert!(
        slug.chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-'),
        "{slug}"
    );
    let (description, suffix) = slug.rsplit_once('-').unwrap();
    assert!(description.chars().count() <= 32, "{slug}");
    assert_eq!(suffix.len(), 4, "{slug}");
    assert!(task.id.0.starts_with(suffix), "{slug}");

    let other = Task::new("Fix: the LOGIN form!", "A fix");
    assert_ne!(slug_for(&other), slug);
}

fn commit_all(repo: &Path, message: &str) {
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", message]);
}

fn ignore(repo: &Path, lines: &[&str]) {
    let ignore = repo.join(".gitignore");
    let mut contents = fs::read_to_string(&ignore).unwrap_or_default();
    for line in lines {
        contents.push_str(line);
        contents.push('\n');
    }
    fs::write(&ignore, contents).unwrap();
}

#[tokio::test]
async fn shared_dirs_and_include_paths_are_copied_not_shared_back() {
    let (store, _bus, service, workspace_id, repo, _temp) = setup().await;
    let repo = repo.canonicalize().unwrap();
    ignore(&repo, &["node_modules/", ".cache/", ".env", ".vscode/"]);
    commit_all(&repo, "ignore local paths");

    fs::create_dir_all(repo.join("node_modules").join("pkg")).unwrap();
    fs::write(
        repo.join("node_modules").join("pkg").join("index.js"),
        "module\n",
    )
    .unwrap();
    fs::create_dir_all(repo.join(".cache")).unwrap();
    fs::write(repo.join(".cache").join("data"), "cached\n").unwrap();
    fs::write(repo.join(".env"), "SECRET=1\n").unwrap();
    fs::create_dir_all(repo.join(".vscode")).unwrap();
    fs::write(repo.join(".vscode").join("settings.json"), "{}\n").unwrap();
    fs::write(
        repo.join(".worktreeinclude"),
        ".env\n.vscode/settings.json\n# comment\nnot*glob\ntracked/kept.txt\n",
    )
    .unwrap();
    fs::write(
        repo.join("cowbot.yaml"),
        "worktree:\n  shared_dirs:\n    - node_modules\n    - .cache\n    - missing\n    - tracked\n    - README.md\n",
    )
    .unwrap();
    fs::create_dir_all(repo.join("tracked")).unwrap();
    fs::write(repo.join("tracked").join("kept.txt"), "tracked\n").unwrap();
    commit_all(&repo, "include file");

    let task = make_task(&store, &workspace_id, "Prepare environment").await;
    service
        .request(&task.id, "project-1", repo.to_str().unwrap(), "main")
        .await
        .unwrap();
    let ready = service.prepare(&task.id).await.unwrap();
    let worktree = PathBuf::from(&ready.worktree_path);

    // Shared directories are materialized in the worktree, existing ignored
    // directories only.
    assert!(worktree
        .join("node_modules")
        .join("pkg")
        .join("index.js")
        .is_file());
    assert!(worktree.join(".cache").join("data").is_file());
    // Missing, tracked, and tracked-file paths are skipped.
    assert!(!worktree.join("missing").exists());
    assert_eq!(
        fs::read_to_string(worktree.join("tracked").join("kept.txt")).unwrap(),
        "tracked\n"
    );
    // Included files are copied, not linked.
    assert_eq!(
        fs::read_to_string(worktree.join(".env")).unwrap(),
        "SECRET=1\n"
    );
    assert_eq!(
        fs::read_to_string(worktree.join(".vscode").join("settings.json")).unwrap(),
        "{}\n"
    );
    // The worktree's own changes never flow back to the main checkout.
    fs::write(worktree.join(".env"), "LOCAL=2\n").unwrap();
    assert_eq!(fs::read_to_string(repo.join(".env")).unwrap(), "SECRET=1\n");
    // The copied paths are excluded locally so they do not show as untracked.
    let status = git(&worktree, &["status", "--porcelain"]);
    assert!(status.is_empty(), "unexpected status: {status}");
}

#[tokio::test]
async fn setup_and_archive_scripts_are_recorded() {
    let (store, _recorder, service, workspace_id, repo, _temp) = setup().await;
    let repo = repo.canonicalize().unwrap();
    let service = service.with_repo_options(std::sync::Arc::new(|_project_id, _path| {
        cowbot_service::WorktreeRepoOptions {
            shared_dirs: Vec::new(),
            setup: Some("echo prepared > setup.txt".to_string()),
            archive: Some("echo archived > archive.txt".to_string()),
            setup_timeout_seconds: None,
            archive_timeout_seconds: None,
        }
    }));
    let task = make_task(&store, &workspace_id, "Run setup").await;
    service
        .request(&task.id, "project-1", repo.to_str().unwrap(), "main")
        .await
        .unwrap();
    let ready = service.prepare(&task.id).await.unwrap();
    let setup = ready.setup.expect("setup run recorded");
    assert!(setup.success, "{:?}", setup);
    assert_eq!(setup.exit_code, Some(0));
    assert!(Path::new(&ready.worktree_path).join("setup.txt").is_file());

    let removed = service.discard(&task.id).await.unwrap();
    let archive = removed.archive.expect("archive run recorded");
    assert!(archive.success, "{:?}", archive);
}

#[tokio::test]
async fn failed_setup_cleans_up_and_keeps_the_record_requested() {
    let (store, _bus, service, workspace_id, repo, _temp) = setup().await;
    let repo = repo.canonicalize().unwrap();
    let service = service.with_repo_options(std::sync::Arc::new(|_project_id, _path| {
        cowbot_service::WorktreeRepoOptions {
            shared_dirs: Vec::new(),
            setup: Some("echo boom >&2; exit 3".to_string()),
            archive: None,
            setup_timeout_seconds: None,
            archive_timeout_seconds: None,
        }
    }));
    let task = make_task(&store, &workspace_id, "Fail setup").await;
    service
        .request(&task.id, "project-1", repo.to_str().unwrap(), "main")
        .await
        .unwrap();
    let error = service.prepare(&task.id).await.unwrap_err().to_string();
    assert!(error.contains("setup script failed"), "{error}");
    let record = service.get(&task.id).await.unwrap().unwrap();
    assert_eq!(record.status, WorktreeStatus::Requested);
    assert!(record.worktree_path.is_empty());
    let failed = record.setup.expect("failed setup kept");
    assert!(!failed.success);
    assert_eq!(failed.exit_code, Some(3));
    assert!(failed.output.contains("boom"));
    // The branch and checkout were cleaned up.
    assert!(git(&repo, &["branch", "--list", "cowbot/*"])
        .trim()
        .is_empty());
}

#[tokio::test]
async fn status_comment_is_bounded_and_published() {
    let (store, recorder, service, workspace_id, repo, _temp) = setup().await;
    let repo = repo.canonicalize().unwrap();
    let task = make_task(&store, &workspace_id, "Track status").await;
    service
        .request(&task.id, "project-1", repo.to_str().unwrap(), "main")
        .await
        .unwrap();
    service.prepare(&task.id).await.unwrap();

    let updated = service
        .set_status_comment(&task.id, "  in-progress  ")
        .await
        .unwrap();
    assert_eq!(updated.status_comment.as_deref(), Some("in-progress"));
    let cleared = service.set_status_comment(&task.id, "   ").await.unwrap();
    assert_eq!(cleared.status_comment, None);

    let long = "x".repeat(281);
    let error = service
        .set_status_comment(&task.id, &long)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("280"), "{error}");

    let comments = recorder
        .events()
        .iter()
        .filter_map(|event| match &event.payload {
            EventPayload::WorktreeUpdated {
                task_id,
                status_comment,
                ..
            } if task_id == &task.id => Some(status_comment.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(comments.contains(&Some("in-progress".to_string())));
    assert!(comments.contains(&None));
}

#[tokio::test]
async fn enable_for_conversation_sets_worktree_without_touching_permissions() {
    let (store, _recorder, service, _workspace_id, repo, _temp) = setup().await;
    let repo = repo.canonicalize().unwrap();
    let channel = cowbot_core::channel::Channel::conversation(
        "Worktree chat".to_string(),
        "Conversation with Coder".to_string(),
    );
    let agent = cowbot_agent::StandardRoles::coder();
    let workspace = bootstrap_local(&store).await.unwrap().workspace.id;
    store.upsert_agent(&workspace, &agent).await.unwrap();
    let mut settings = cowbot_core::conversation::ConversationSettings::new(
        channel.id.clone(),
        Some("provider-1".to_string()),
        "recording-model".to_string(),
    );
    settings.mode = cowbot_core::conversation::ConversationMode::Group;
    settings.auto_compact = true;
    settings.compact_threshold = 77;
    store
        .create_conversation(
            &workspace,
            &channel,
            &settings,
            std::slice::from_ref(&agent.id),
        )
        .await
        .unwrap();

    let project_path = repo.display().to_string();
    let service = service.with_project_resolver(std::sync::Arc::new(move |id_or_name| {
        (id_or_name == "project-1" || id_or_name == "demo").then(|| {
            cowbot_service::WorktreeProjectRef {
                project_id: "project-1".to_string(),
                path: project_path.clone(),
                base_branch: "main".to_string(),
            }
        })
    }));

    // An unregistered project and a group channel are refused.
    let error = service
        .enable_for_conversation(&channel.id, "missing")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("not registered"), "{error}");

    let (updated, reference) = service
        .enable_for_conversation(&channel.id, "demo")
        .await
        .unwrap();
    assert!(updated.worktree_enabled);
    assert_eq!(updated.worktree_project_id.as_deref(), Some("project-1"));
    assert_eq!(reference.base_branch, "main");
    let reloaded = store
        .get_conversation_settings(&channel.id)
        .await
        .unwrap()
        .unwrap();
    assert!(reloaded.worktree_enabled);
    // Other conversation settings (including routing and compaction) are
    // untouched by enabling a worktree.
    assert_eq!(
        reloaded.mode,
        cowbot_core::conversation::ConversationMode::Group
    );
    assert!(reloaded.auto_compact);
    assert_eq!(reloaded.compact_threshold, 77);

    // A conversation tool enables the worktree for its own bound session and
    // reports that the permission mode is unchanged.
    let other = cowbot_core::channel::Channel::conversation(
        "Second chat".to_string(),
        "Conversation with Coder".to_string(),
    );
    let mut other_settings = cowbot_core::conversation::ConversationSettings::new(
        other.id.clone(),
        Some("provider-1".to_string()),
        "recording-model".to_string(),
    );
    other_settings.mode = cowbot_core::conversation::ConversationMode::Group;
    store
        .create_conversation(
            &workspace,
            &other,
            &other_settings,
            std::slice::from_ref(&agent.id),
        )
        .await
        .unwrap();
    let tool = cowbot_service::EnableWorktreeTool::new(service.clone(), Some(other.id.clone()));
    let call = cowbot_core::tool::ToolCall {
        id: "call-1".to_string(),
        name: cowbot_service::ENABLE_WORKTREE_TOOL_NAME.to_string(),
        arguments: serde_json::json!({ "project": "demo" }),
    };
    let result = cowbot_core::tool::Tool::execute(&tool, &call)
        .await
        .unwrap();
    assert!(result.success, "{:?}", result.output);
    let body: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert_eq!(body["enabled"], true);
    assert_eq!(body["project"], "project-1");
    let settings = store
        .get_conversation_settings(&other.id)
        .await
        .unwrap()
        .unwrap();
    assert!(settings.worktree_enabled);
    assert_eq!(
        settings.mode,
        cowbot_core::conversation::ConversationMode::Group
    );

    // Unbound (profile catalogue) stub refuses outside a session.
    let stub = cowbot_service::EnableWorktreeTool::new(service.clone(), None);
    let refused = cowbot_core::tool::Tool::execute(&stub, &call)
        .await
        .unwrap();
    assert!(!refused.success);
}

mod conversation_worktree {
    use super::*;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use cowbot_core::error::CowResult;
    use cowbot_core::task::TaskSource;
    use cowbot_llm::{ChatCompletionRequest, ChatCompletionResponse, LlmProvider};
    use cowbot_service::{
        ChannelService, ChannelTurnOptions, ConversationService, WorktreeProjectRef,
        WorktreeService,
    };
    use cowbot_tools::ToolRegistry;

    struct CapturingLlm {
        requests: Mutex<Vec<ChatCompletionRequest>>,
    }

    #[async_trait]
    impl LlmProvider for CapturingLlm {
        fn name(&self) -> &str {
            "capturing"
        }

        async fn chat_complete(
            &self,
            request: &ChatCompletionRequest,
        ) -> CowResult<ChatCompletionResponse> {
            self.requests.lock().unwrap().push(request.clone());
            Ok(ChatCompletionResponse {
                content: Some("done".to_string()),
                tool_calls: Vec::new(),
                finish_reason: Some("stop".to_string()),
                usage: None,
                raw_usage: None,
            })
        }
    }

    fn options() -> ChannelTurnOptions {
        ChannelTurnOptions {
            approval_level: cowbot_core::approval::ApprovalLevel::Trusted,
            max_concurrency: 2,
            use_model_permissions: false,
            approval_timeout: None,
            platform_context: None,
            where_from: Default::default(),
            participant_capacity: Vec::new(),
        }
    }

    async fn fixture(
        project_path: &str,
    ) -> (
        Store,
        ConversationService,
        ChannelService,
        cowbot_core::channel::Channel,
        Arc<CapturingLlm>,
    ) {
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let context = bootstrap_local(&store).await.unwrap();
        let agent = cowbot_agent::StandardRoles::coder();
        let reviewer = cowbot_agent::StandardRoles::reviewer();
        store
            .upsert_agent(&context.workspace.id, &agent)
            .await
            .unwrap();
        store
            .upsert_agent(&context.workspace.id, &reviewer)
            .await
            .unwrap();
        let bus = cowbot_bus::EventBus::default_bus();
        let worktrees =
            WorktreeService::new(store.clone(), bus.clone()).with_project_resolver(Arc::new({
                let project_path = project_path.to_string();
                move |id_or_name| {
                    (id_or_name == "project-1").then(|| WorktreeProjectRef {
                        project_id: "project-1".to_string(),
                        path: project_path.clone(),
                        base_branch: "main".to_string(),
                    })
                }
            }));
        let service =
            ConversationService::new(store.clone(), bus.clone(), context.workspace.id.clone())
                .with_worktrees(worktrees);
        let channels = ChannelService::new(store.clone(), bus);
        let channel = service
            .create_group_in_worktree(
                Some("Worktree crew"),
                &[agent.id.clone(), reviewer.id.clone()],
                Some("provider-1".to_string()),
                "recording-model",
                None,
                Some("project-1"),
            )
            .await
            .unwrap();
        let llm = Arc::new(CapturingLlm {
            requests: Mutex::new(Vec::new()),
        });
        (store, service, channels, channel, llm)
    }

    #[tokio::test]
    async fn conversation_worktree_is_prepared_once_and_noted_in_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let repo = init_repo(temp.path()).canonicalize().unwrap();
        let (store, service, channels, channel, llm) = fixture(repo.to_str().unwrap()).await;
        let message = channels
            .post_message(
                &channel.id,
                cowbot_core::channel::Sender::User("user-1".to_string()),
                "@Cow-Coder do the work",
            )
            .await
            .unwrap();
        service
            .reply(
                &channel.id,
                &message,
                llm.clone(),
                ToolRegistry::new(),
                &options(),
            )
            .await
            .unwrap();

        let settings = store
            .get_conversation_settings(&channel.id)
            .await
            .unwrap()
            .unwrap();
        assert!(settings.worktree_enabled);
        let owner = settings
            .worktree_task_id
            .clone()
            .expect("owner task recorded");
        let owner_task = store.get_task(&owner).await.unwrap().unwrap();
        assert_eq!(owner_task.source, TaskSource::ConversationWorktree);
        assert!(owner_task.source.is_turn());
        let record = store.get_worktree(&owner).await.unwrap().unwrap();
        assert_eq!(record.status, WorktreeStatus::Ready);
        assert!(Path::new(&record.worktree_path).join("README.md").is_file());

        let requests = llm.requests.lock().unwrap().clone();
        assert!(!requests.is_empty());
        let system = requests[0].messages[0].content.clone();
        assert!(system.contains("Git worktree"), "{system}");
        assert!(system.contains(&record.worktree_path), "{system}");

        // A second turn reuses the same checkout and owner task.
        let second = channels
            .post_message(
                &channel.id,
                cowbot_core::channel::Sender::User("user-1".to_string()),
                "@Cow-Coder continue",
            )
            .await
            .unwrap();
        service
            .reply(
                &channel.id,
                &second,
                llm.clone(),
                ToolRegistry::new(),
                &options(),
            )
            .await
            .unwrap();
        let settings = store
            .get_conversation_settings(&channel.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(settings.worktree_task_id, Some(owner.clone()));
        let record_again = store.get_worktree(&owner).await.unwrap().unwrap();
        assert_eq!(record_again.worktree_path, record.worktree_path);
    }

    #[tokio::test]
    async fn worktree_preparation_failure_posts_a_notice_and_skips_the_turn() {
        let temp = tempfile::tempdir().unwrap();
        let repo = init_repo(temp.path()).canonicalize().unwrap();
        // A setup script that fails aborts the first turn after posting a notice.
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let context = bootstrap_local(&store).await.unwrap();
        let agent = cowbot_agent::StandardRoles::coder();
        let reviewer = cowbot_agent::StandardRoles::reviewer();
        store
            .upsert_agent(&context.workspace.id, &agent)
            .await
            .unwrap();
        store
            .upsert_agent(&context.workspace.id, &reviewer)
            .await
            .unwrap();
        let bus = cowbot_bus::EventBus::default_bus();
        let repo_path = repo.display().to_string();
        let worktrees = WorktreeService::new(store.clone(), bus.clone())
            .with_project_resolver(Arc::new(move |id_or_name| {
                (id_or_name == "project-1").then(|| WorktreeProjectRef {
                    project_id: "project-1".to_string(),
                    path: repo_path.clone(),
                    base_branch: "main".to_string(),
                })
            }))
            .with_repo_options(Arc::new(|_project_id, _path| {
                cowbot_service::WorktreeRepoOptions {
                    shared_dirs: Vec::new(),
                    setup: Some("exit 7".to_string()),
                    archive: None,
                    setup_timeout_seconds: None,
                    archive_timeout_seconds: None,
                }
            }));
        let service =
            ConversationService::new(store.clone(), bus.clone(), context.workspace.id.clone())
                .with_worktrees(worktrees);
        let channels = ChannelService::new(store.clone(), bus);
        let channel = service
            .create_group_in_worktree(
                Some("Broken worktree"),
                &[agent.id.clone(), reviewer.id.clone()],
                Some("provider-1".to_string()),
                "recording-model",
                None,
                Some("project-1"),
            )
            .await
            .unwrap();
        let llm = Arc::new(CapturingLlm {
            requests: Mutex::new(Vec::new()),
        });
        let message = channels
            .post_message(
                &channel.id,
                cowbot_core::channel::Sender::User("user-1".to_string()),
                "@Cow-Coder go",
            )
            .await
            .unwrap();
        let error = service
            .reply(
                &channel.id,
                &message,
                llm.clone(),
                ToolRegistry::new(),
                &options(),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("setup script failed"), "{error}");
        assert!(llm.requests.lock().unwrap().is_empty());
        let messages = channels.list_messages(&channel.id, 50).await.unwrap();
        assert!(
            messages
                .iter()
                .any(|message| message.content.contains("could not be prepared")),
            "{messages:?}"
        );
    }
}
