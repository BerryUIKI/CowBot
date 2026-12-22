use super::*;

fn sample_provider(id: &str, name: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: name.to_string(),
        protocol: ProviderProtocol::OpenAi,
        base_url: "https://api.example.com/v1".to_string(),
        source: ProviderSource::Manual,
        models: vec!["example-model".to_string()],
        model: "example-model".to_string(),
        model_metadata: BTreeMap::new(),
        api_key: Some("secret".to_string()),
    }
}

#[test]
fn missing_file_loads_defaults() {
    let root = tempfile::tempdir().unwrap();
    let config = load(&root.path().join(CONFIG_FILE)).unwrap();
    assert_eq!(config, AppConfig::default());
    assert!(config.providers.is_empty());
    assert!(config.active_provider_id.is_none());
    assert!(!config.onboarding_completed);
    assert!(config.auto_check_updates);
}

#[test]
fn legacy_config_files_are_treated_as_onboarded() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"active_provider_id":null,"providers":[]}"#,
    )
    .unwrap();

    assert!(load(&path).unwrap().onboarding_completed);
}

#[test]
fn explicit_onboarding_state_is_preserved() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"providers":[],"onboarding_completed":false}"#,
    )
    .unwrap();

    assert!(!load(&path).unwrap().onboarding_completed);
}

#[test]
fn legacy_config_files_enable_update_checks() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(&path, r#"{"version":1,"providers":[]}"#).unwrap();

    assert!(load(&path).unwrap().auto_check_updates);
}

#[test]
fn explicit_update_preference_is_preserved() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"providers":[],"auto_check_updates":false}"#,
    )
    .unwrap();

    assert!(!load(&path).unwrap().auto_check_updates);
}

#[test]
fn ui_locale_is_optional_and_preserved() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(&path, r#"{"version":1,"providers":[]}"#).unwrap();
    assert!(load(&path).unwrap().ui_locale.is_none());

    let config = AppConfig {
        ui_locale: Some("zh-TW".to_string()),
        ..AppConfig::default()
    };
    save(&path, &config).unwrap();

    assert_eq!(load(&path).unwrap().ui_locale.as_deref(), Some("zh-TW"));
}

#[test]
fn agent_bot_tags_default_to_off_and_are_preserved() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(&path, r#"{"version":1,"providers":[]}"#).unwrap();
    assert!(!load(&path).unwrap().show_agent_bot_tags);

    let config = AppConfig {
        show_agent_bot_tags: true,
        ..AppConfig::default()
    };
    save(&path, &config).unwrap();

    assert!(load(&path).unwrap().show_agent_bot_tags);
}

#[test]
fn close_to_tray_defaults_on_for_existing_configurations() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    // A file written before the tray existed must still keep CowBot running
    // when its window closes (ADR-0064).
    fs::write(&path, r#"{"version":1,"providers":[]}"#).unwrap();
    assert!(load(&path).unwrap().close_to_tray);

    let config = AppConfig {
        close_to_tray: false,
        ..AppConfig::default()
    };
    save(&path, &config).unwrap();

    assert!(!load(&path).unwrap().close_to_tray);
}

#[test]
fn appearance_defaults_are_absent_and_preserved() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    // A file written before skins existed follows the system mode on the
    // default skin, and the getter in `commands` fills those defaults in.
    fs::write(&path, r#"{"version":1,"providers":[]}"#).unwrap();
    let legacy = load(&path).unwrap();
    assert!(legacy.active_skin.is_none());
    assert!(legacy.appearance_mode.is_none());

    let config = AppConfig {
        active_skin: Some("mono".to_string()),
        appearance_mode: Some("light".to_string()),
        ..AppConfig::default()
    };
    save(&path, &config).unwrap();

    let loaded = load(&path).unwrap();
    assert_eq!(loaded.active_skin.as_deref(), Some("mono"));
    assert_eq!(loaded.appearance_mode.as_deref(), Some("light"));
}

#[test]
fn notification_sound_defaults_to_default_and_round_trips() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(&path, r#"{"version":1,"providers":[]}"#).unwrap();
    let legacy = load(&path).unwrap();
    assert_eq!(legacy.notifications_sound, "default");

    let config = AppConfig {
        notifications_sound: "ping".to_string(),
        ..AppConfig::default()
    };
    save(&path, &config).unwrap();

    let saved = load(&path).unwrap();
    assert_eq!(saved.notifications_sound, "ping");
}

#[test]
fn notifications_default_on_for_existing_configurations() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(&path, r#"{"version":1,"providers":[]}"#).unwrap();
    assert!(load(&path).unwrap().notifications_enabled);

    let config = AppConfig {
        notifications_enabled: false,
        ..AppConfig::default()
    };
    save(&path, &config).unwrap();

    assert!(!load(&path).unwrap().notifications_enabled);
}

#[test]
fn save_and_load_roundtrip() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    let config = AppConfig {
        active_provider_id: Some("one".to_string()),
        providers: vec![sample_provider("one", "Example")],
        onboarding_completed: true,
        auto_check_updates: true,
        ui_locale: None,
        active_skin: None,
        appearance_mode: None,
        show_agent_bot_tags: false,
        close_to_tray: true,
        open_profiles_in_windows: false,
        secondary_windows: Vec::new(),
        notifications_enabled: false,
        notifications_sound: "chime".to_string(),
        database_dir: None,
        active_workspace_database: Some("workspaces/one.db".to_string()),
        workspaces: vec![WorkspaceEntry {
            database: "workspaces/one.db".to_string(),
            name: "Team".to_string(),
        }],
        projects: vec![ProjectEntry {
            id: "project-1".to_string(),
            name: "cowbot".to_string(),
            path: "/repos/cowbot".to_string(),
            worktree_shared_dirs: vec!["node_modules".to_string()],
            worktree_setup: Some("npm ci".to_string()),
            worktree_archive: None,
        }],
        backend: BackendMode::Server,
        server: Some(connection()),
        official: None,
    };

    save(&path, &config).unwrap();

    assert_eq!(load(&path).unwrap(), config);
    assert!(!path.with_extension("json.tmp").exists());
}

#[test]
fn load_tolerates_unknown_fields() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"active_provider_id":null,"providers":[],"future":true}"#,
    )
    .unwrap();

    let config = load(&path).unwrap();
    assert!(config.providers.is_empty());
}

#[test]
fn legacy_files_have_no_workspace_registry() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(&path, r#"{"version":1,"providers":[]}"#).unwrap();

    let config = load(&path).unwrap();

    assert!(config.active_workspace_database.is_none());
    assert!(config.workspaces.is_empty());
    assert!(config.projects.is_empty());
}

#[test]
fn workspace_database_paths_stay_inside_app_data() {
    let root = Path::new("app-data");

    assert_eq!(
        resolve_database_path(root, DEFAULT_DATABASE).unwrap(),
        root.join(DEFAULT_DATABASE)
    );
    assert_eq!(
        resolve_database_path(root, "workspaces/one.db").unwrap(),
        root.join("workspaces/one.db")
    );
    assert!(resolve_database_path(root, "").is_err());
    assert!(resolve_database_path(root, "..").is_err());
    assert!(resolve_database_path(root, "../escape.db").is_err());
    assert!(resolve_database_path(root, "/absolute.db").is_err());
}

#[test]
fn debug_builds_keep_their_data_in_a_dev_subdirectory() {
    let root = Path::new("app-data");

    assert_eq!(
        resolve_data_dir_with(root, true, None),
        root.join(DEV_DATA_DIR)
    );
    assert_eq!(resolve_data_dir_with(root, false, None), root);
}

#[test]
fn the_data_dir_override_wins_and_relative_values_join_the_app_data() {
    let root = Path::new("app-data");

    assert_eq!(
        resolve_data_dir_with(root, true, Some(OsString::from("/scratch/cowbot"))),
        PathBuf::from("/scratch/cowbot")
    );
    assert_eq!(
        resolve_data_dir_with(root, false, Some(OsString::from("scratch"))),
        root.join("scratch")
    );
    // An empty value means "not set", so the build default still applies.
    assert_eq!(
        resolve_data_dir_with(root, true, Some(OsString::new())),
        root.join(DEV_DATA_DIR)
    );
}

#[test]
fn a_configured_database_folder_must_be_absolute() {
    let root = Path::new("app-data");
    let folder = tempfile::tempdir().unwrap();
    let mut config = AppConfig::default();

    assert_eq!(resolve_database_dir(root, &config), root);

    config.database_dir = Some("relative/databases".to_string());
    assert_eq!(resolve_database_dir(root, &config), root);

    config.database_dir = Some(folder.path().to_string_lossy().into_owned());
    assert_eq!(resolve_database_dir(root, &config), folder.path());
}

#[test]
fn providers_without_a_protocol_default_to_openai() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"active_provider_id":"p1","providers":[{"id":"p1","name":"Legacy","base_url":"https://api.example.com/v1","model":"m"}]}"#,
    )
    .unwrap();

    let config = load(&path).unwrap();

    assert_eq!(config.providers[0].protocol, ProviderProtocol::OpenAi);
}

/// A configuration written before the official provider existed (ADR-0079)
/// must load untouched: no account, and every provider a manual one.
#[test]
fn a_config_from_before_the_official_provider_still_loads() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"active_provider_id":"p1","providers":[{"id":"p1","name":"Mine","base_url":"https://api.example.com/v1","model":"m","api_key":"secret"}]}"#,
    )
    .unwrap();

    let config = load(&path).unwrap();

    assert!(config.official.is_none());
    assert_eq!(config.providers[0].source, ProviderSource::Manual);
}

#[test]
fn an_official_provider_and_its_account_round_trip() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    let account = OfficialAccount {
        session: "usc_abc".to_string(),
        expires_at: Some(chrono::Utc::now()),
        username: "alice".to_string(),
        user_id: 2,
        key_id: Some(3),
        base_url: "https://api.cowbot.top".to_string(),
    };
    let mut config = AppConfig {
        official: Some(account.clone()),
        active_provider_id: Some("official-2".to_string()),
        ..AppConfig::default()
    };
    config.providers.push(
        make_official_provider(
            "official-2".to_string(),
            "CowBot",
            ProviderProtocol::OpenAi,
            "https://api.cowbot.top/v1",
            &["m".to_string()],
            "m",
            Some("sk-1"),
            BTreeMap::new(),
        )
        .unwrap(),
    );

    save(&path, &config).unwrap();
    let reloaded = load(&path).unwrap();

    assert_eq!(reloaded.official, Some(account));
    assert!(reloaded.providers[0].source.is_official());
}

/// The key-only source is written and read back under its own name, and the
/// two existing spellings do not change: a `config.json` written by an
/// older build must keep loading, and an older build must keep reading a
/// manual or account provider.
#[test]
fn a_key_only_provider_round_trips_and_keeps_the_other_spellings() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    let mut config = AppConfig::default();
    config.providers.push(
        make_official_key_provider(
            "official-key".to_string(),
            "CowBot",
            ProviderProtocol::OpenAi,
            "https://api.cowbot.top/v1",
            &["m".to_string()],
            "m",
            Some("sk-1"),
            BTreeMap::new(),
        )
        .unwrap(),
    );

    save(&path, &config).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(
        raw.contains(r#""source": "official-key""#) || raw.contains(r#""source":"official-key""#),
        "{raw}"
    );
    let reloaded = load(&path).unwrap();

    assert_eq!(reloaded.providers[0].source, ProviderSource::OfficialKey);
    assert!(reloaded.providers[0].source.is_official());
    assert!(!reloaded.providers[0].source.is_account());
    assert_eq!(
        serde_json::to_string(&ProviderSource::Manual).unwrap(),
        "\"manual\""
    );
    assert_eq!(
        serde_json::to_string(&ProviderSource::Official).unwrap(),
        "\"official\""
    );
}

/// A price is kept even when the window is unknown. The official gateway
/// reports prices before it reports windows, and dropping the entry would
/// price every official turn at nothing.
#[test]
fn metadata_keeps_a_price_without_a_window() {
    let mut metadata = BTreeMap::new();
    metadata.insert(
        "m".to_string(),
        ModelMetadata {
            input_per_million: Some("0.27".to_string()),
            ..ModelMetadata::default()
        },
    );

    let provider = make_provider(
        "p".to_string(),
        "P",
        ProviderProtocol::OpenAi,
        "https://api.example.com/v1",
        &["m".to_string()],
        "m",
        None,
        metadata,
    )
    .unwrap();

    assert_eq!(
        provider.model_metadata["m"].input_per_million.as_deref(),
        Some("0.27")
    );
    assert_eq!(provider.model_metadata["m"].context_window, None);
}

#[test]
fn protocols_serialize_to_stable_names() {
    let config = AppConfig {
        providers: vec![
            ProviderConfig {
                protocol: ProviderProtocol::OpenAi,
                ..sample_provider("one", "One")
            },
            ProviderConfig {
                protocol: ProviderProtocol::Anthropic,
                ..sample_provider("two", "Two")
            },
            ProviderConfig {
                protocol: ProviderProtocol::OpenAiResponses,
                ..sample_provider("three", "Three")
            },
        ],
        ..AppConfig::default()
    };

    let value = serde_json::to_value(&config).unwrap();

    assert_eq!(value["providers"][0]["protocol"], "openai");
    assert_eq!(value["providers"][1]["protocol"], "anthropic");
    assert_eq!(value["providers"][2]["protocol"], "openai-responses");
}

#[test]
fn resolve_uses_the_active_provider() {
    let config = AppConfig {
        providers: vec![sample_provider("one", "One"), sample_provider("two", "Two")],
        active_provider_id: Some("two".to_string()),
        ..AppConfig::default()
    };

    let resolved = resolve_active(&config);

    assert_eq!(
        resolved.kind,
        ProviderKind::Remote(ProviderProtocol::OpenAi)
    );
    assert_eq!(resolved.model, "example-model");
    assert_eq!(
        resolved.base_url.as_deref(),
        Some("https://api.example.com/v1")
    );
    assert_eq!(resolved.api_key.as_deref(), Some("secret"));
}

#[test]
fn resolve_carries_the_provider_protocol() {
    let config = AppConfig {
        providers: vec![ProviderConfig {
            protocol: ProviderProtocol::Anthropic,
            ..sample_provider("claude", "Claude")
        }],
        active_provider_id: Some("claude".to_string()),
        ..AppConfig::default()
    };

    assert_eq!(
        resolve_active(&config).kind,
        ProviderKind::Remote(ProviderProtocol::Anthropic)
    );
}

#[test]
fn resolve_falls_back_to_mock_without_an_active_provider() {
    let config = AppConfig {
        providers: vec![sample_provider("one", "One")],
        ..AppConfig::default()
    };

    let resolved = resolve_active(&config);

    assert_eq!(resolved.kind, ProviderKind::Mock);
    assert_eq!(resolved.model, DEFAULT_MODEL);
    assert!(resolved.base_url.is_none());
    assert!(resolved.api_key.is_none());
}

#[test]
fn resolve_falls_back_to_mock_when_the_active_id_is_unknown() {
    let config = AppConfig {
        providers: vec![sample_provider("one", "One")],
        active_provider_id: Some("missing".to_string()),
        ..AppConfig::default()
    };

    assert_eq!(resolve_active(&config).kind, ProviderKind::Mock);
}

#[test]
fn providers_without_models_load_with_the_active_model() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"active_provider_id":"p1","providers":[{"id":"p1","name":"Legacy","base_url":"https://api.example.com/v1","model":"legacy-model"}]}"#,
    )
    .unwrap();

    let config = load(&path).unwrap();

    assert_eq!(config.providers[0].models, vec!["legacy-model".to_string()]);
}

#[test]
fn loaded_models_are_deduplicated_and_include_the_active_one() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"active_provider_id":"p1","providers":[{"id":"p1","name":"Hand edited","base_url":"https://api.example.com/v1","models":["gpt-4o"," gpt-4o ","","gpt-4o-mini"],"model":"gpt-4o-mini"}]}"#,
    )
    .unwrap();

    let config = load(&path).unwrap();

    assert_eq!(
        config.providers[0].models,
        vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()]
    );
}

#[test]
fn saved_models_are_normalized_and_include_the_active_model() {
    let provider = make_provider(
        "id".into(),
        "Name",
        ProviderProtocol::OpenAi,
        "https://a.test/v1",
        &[
            "gpt-4o".to_string(),
            " gpt-4o ".to_string(),
            " ".to_string(),
            "gpt-4o-mini".to_string(),
        ],
        "gpt-4o-mini",
        None,
        BTreeMap::new(),
    )
    .unwrap();

    assert_eq!(
        provider.models,
        vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()]
    );

    let provider = make_provider(
        "id".into(),
        "Name",
        ProviderProtocol::OpenAi,
        "https://a.test/v1",
        &["gpt-4o".to_string()],
        "o3",
        None,
        BTreeMap::new(),
    )
    .unwrap();

    assert_eq!(
        provider.models,
        vec!["gpt-4o".to_string(), "o3".to_string()]
    );
}

#[test]
fn legacy_provider_files_load_without_model_metadata() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(
        &path,
        r#"{"version":1,"active_provider_id":"p1","providers":[{"id":"p1","name":"Legacy","base_url":"https://api.example.com/v1","model":"m"}]}"#,
    )
    .unwrap();

    let config = load(&path).unwrap();
    assert!(config.providers[0].model_metadata.is_empty());
}

#[test]
fn model_metadata_round_trips_and_empty_values_are_dropped() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    let mut metadata = BTreeMap::new();
    metadata.insert(
        "deepseek-chat".to_string(),
        ModelMetadata {
            context_window: Some(128_000),
            max_output_tokens: Some(8_192),
            ..ModelMetadata::default()
        },
    );
    metadata.insert("empty-model".to_string(), ModelMetadata::default());

    let provider = make_provider(
        "p1".into(),
        "DeepSeek",
        ProviderProtocol::OpenAi,
        "https://api.deepseek.com",
        &["deepseek-chat".to_string(), "empty-model".to_string()],
        "deepseek-chat",
        None,
        metadata,
    )
    .unwrap();
    assert_eq!(provider.model_metadata.len(), 1);

    let config = AppConfig {
        providers: vec![provider],
        active_provider_id: Some("p1".to_string()),
        ..AppConfig::default()
    };
    save(&path, &config).unwrap();

    assert_eq!(load(&path).unwrap(), config);
    let raw = fs::read_to_string(&path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let metadata = &value["providers"][0]["model_metadata"];
    assert_eq!(metadata["deepseek-chat"]["context_window"], 128_000);
    assert!(metadata.get("empty-model").is_none());
}

#[test]
fn base_url_requires_an_absolute_http_url() {
    assert!(normalize_base_url("api.example.com/v1").is_err());
    assert!(normalize_base_url("ftp://api.example.com").is_err());
    assert!(normalize_base_url("https://").is_err());
    assert_eq!(
        normalize_base_url("https://api.example.com/v1/").unwrap(),
        "https://api.example.com/v1"
    );
}

#[test]
fn provider_requires_a_name_model_and_url() {
    assert!(make_provider(
        "id".into(),
        " ",
        ProviderProtocol::OpenAi,
        "https://a.test/v1",
        &[],
        "m",
        None,
        BTreeMap::new()
    )
    .is_err());
    assert!(make_provider(
        "id".into(),
        "Name",
        ProviderProtocol::OpenAi,
        "",
        &[],
        "m",
        None,
        BTreeMap::new()
    )
    .is_err());
    assert!(make_provider(
        "id".into(),
        "Name",
        ProviderProtocol::OpenAi,
        "https://a.test/v1",
        &[],
        " ",
        None,
        BTreeMap::new()
    )
    .is_err());
    assert!(make_provider(
        "id".into(),
        "Name",
        ProviderProtocol::Anthropic,
        "https://a.test/v1",
        &[],
        "m",
        None,
        BTreeMap::new()
    )
    .is_ok());
}

#[test]
fn blank_api_keys_are_treated_as_absent() {
    assert_eq!(normalize_api_key(None), None);
    assert_eq!(normalize_api_key(Some("   ")), None);
    assert_eq!(normalize_api_key(Some(" key ")), Some("key".to_string()));
}

#[test]
fn new_provider_ids_do_not_collide() {
    let existing = vec![sample_provider("provider-42", "One")];
    assert_eq!(provider_id_for(42, &existing), "provider-42-1");
    assert_eq!(provider_id_for(43, &existing), "provider-43");
    assert!(new_provider_id(&existing).starts_with("provider-"));
}

fn init_repository(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let run = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);
    run(&["config", "commit.gpgsign", "false"]);
    fs::write(repo.join("README.md"), "initial\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "initial"]);
    repo
}

#[test]
fn project_ids_do_not_collide() {
    let existing = vec![ProjectEntry {
        id: "project-42".to_string(),
        name: "one".to_string(),
        path: "/one".to_string(),
        worktree_shared_dirs: Vec::new(),
        worktree_setup: None,
        worktree_archive: None,
    }];
    assert_eq!(project_id_for(42, &existing), "project-42-1");
    assert_eq!(project_id_for(43, &existing), "project-43");
    assert!(new_project_id(&existing).starts_with("project-"));
}

#[test]
fn resolving_a_folder_uses_the_repository_root() {
    let root = tempfile::tempdir().unwrap();
    let repo = init_repository(root.path());
    let nested = repo.join("apps").join("web");
    fs::create_dir_all(&nested).unwrap();

    assert_eq!(
        resolve_project_root(nested.to_str().unwrap()).unwrap(),
        fs::canonicalize(&repo).unwrap()
    );
}

#[test]
fn registering_projects_rejects_duplicates_and_non_repositories() {
    let root = tempfile::tempdir().unwrap();
    let repo = init_repository(root.path());
    let plain = root.path().join("plain");
    fs::create_dir_all(&plain).unwrap();

    let mut config = AppConfig::default();
    let added = add_project(&mut config, repo.to_str().unwrap()).unwrap();
    assert_eq!(added.name, "repo");
    assert_eq!(config.projects.len(), 1);
    assert_eq!(
        config.project("repo").map(|project| project.id.as_str()),
        Some(added.id.as_str())
    );

    let nested = repo.join("apps");
    fs::create_dir_all(&nested).unwrap();
    let duplicate = add_project(&mut config, nested.to_str().unwrap()).unwrap_err();
    assert!(duplicate.contains("already registered"), "{duplicate}");

    let error = add_project(&mut config, plain.to_str().unwrap()).unwrap_err();
    assert!(error.contains("not inside a git work tree"), "{error}");
    assert_eq!(config.projects.len(), 1);
}

#[test]
fn project_branches_include_the_current_branch() {
    let root = tempfile::tempdir().unwrap();
    let repo = init_repository(root.path());
    let output = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["branch", "feature/other"])
        .output()
        .unwrap();
    assert!(output.status.success());

    let listing = project_branches(repo.to_str().unwrap()).unwrap();

    assert_eq!(listing.current.as_deref(), Some("main"));
    assert!(listing.branches.iter().any(|branch| branch == "main"));
    assert!(listing
        .branches
        .iter()
        .any(|branch| branch == "feature/other"));
}

#[test]
fn removing_a_project_keeps_its_files() {
    let root = tempfile::tempdir().unwrap();
    let repo = init_repository(root.path());
    let mut config = AppConfig::default();
    let added = add_project(&mut config, repo.to_str().unwrap()).unwrap();

    let removed = remove_project(&mut config, "repo").unwrap();

    assert_eq!(removed, added);
    assert!(config.projects.is_empty());
    assert!(repo.exists());
    assert!(remove_project(&mut config, "repo").is_err());
}

#[test]
fn project_views_report_availability() {
    let root = tempfile::tempdir().unwrap();
    let repo = init_repository(root.path());
    let mut config = AppConfig::default();
    let added = add_project(&mut config, repo.to_str().unwrap()).unwrap();

    let view = project_view(&added);
    assert!(view.available);
    assert_eq!(view.current_branch.as_deref(), Some("main"));

    let missing = ProjectEntry {
        id: "project-missing".to_string(),
        name: "missing".to_string(),
        path: root.path().join("gone").display().to_string(),
        worktree_shared_dirs: Vec::new(),
        worktree_setup: None,
        worktree_archive: None,
    };
    let view = project_view(&missing);
    assert!(!view.available);
    assert!(view.current_branch.is_none());
}

#[cfg(unix)]
#[test]
fn saved_config_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    save(&path, &AppConfig::default()).unwrap();

    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

fn connection() -> ServerConnection {
    ServerConnection {
        base_url: "https://team.example.com".to_string(),
        email: "owner@example.com".to_string(),
        workspace_id: "ws-1".to_string(),
        workspace_name: "Research".to_string(),
        token: "session-token".to_string(),
    }
}

#[test]
fn a_configuration_without_a_backend_stays_local() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    fs::write(&path, r#"{"providers":[]}"#).unwrap();

    let config = load(&path).unwrap();
    assert_eq!(config.backend, BackendMode::Local);
    assert!(!config.uses_server());
    assert!(config.active_server().is_none());
}

#[test]
fn a_server_connection_round_trips_through_the_configuration() {
    let root = tempfile::tempdir().unwrap();
    let path = config_path(root.path());
    let mut config = AppConfig {
        backend: BackendMode::Server,
        server: Some(connection()),
        ..AppConfig::default()
    };
    save(&path, &config).unwrap();

    let loaded = load(&path).unwrap();
    assert_eq!(loaded, config);
    assert!(loaded.uses_server());
    assert_eq!(
        loaded
            .active_server()
            .map(|saved| saved.workspace_name.as_str()),
        Some("Research")
    );

    // Turning server mode off keeps the saved coordinates so the switch
    // back does not ask for the password again.
    config.backend = BackendMode::Local;
    save(&path, &config).unwrap();
    let loaded = load(&path).unwrap();
    assert!(loaded.server.is_some());
    assert!(loaded.active_server().is_none());
}

#[test]
fn server_mode_without_a_usable_connection_falls_back_to_local() {
    let mut config = AppConfig {
        backend: BackendMode::Server,
        server: Some(ServerConnection {
            token: String::new(),
            ..connection()
        }),
        ..AppConfig::default()
    };
    assert!(config.active_server().is_none());

    config.server = None;
    assert!(config.active_server().is_none());
}

#[test]
fn project_worktree_config_normalizes_shared_dirs_and_scripts() {
    let root = tempfile::tempdir().unwrap();
    let repo = init_repository(root.path());
    let mut config = AppConfig::default();
    let project = add_project(&mut config, repo.to_str().unwrap()).unwrap();
    assert!(project.worktree_shared_dirs.is_empty());
    assert!(project.worktree_setup.is_none());
    assert!(project.worktree_archive.is_none());

    let updated = set_project_worktree_config(
        &mut config,
        &project.id,
        ProjectWorktreeConfig {
            worktree_shared_dirs: vec![
                " node_modules ".to_string(),
                "./.cache".to_string(),
                "../escape".to_string(),
                "glob/*".to_string(),
                "".to_string(),
                "node_modules".to_string(),
            ],
            worktree_setup: Some("  npm ci  ".to_string()),
            worktree_archive: Some("   ".to_string()),
        },
    )
    .unwrap();
    assert_eq!(updated.worktree_shared_dirs, vec!["node_modules", ".cache"]);
    assert_eq!(updated.worktree_setup.as_deref(), Some("npm ci"));
    assert_eq!(updated.worktree_archive, None);
    assert!(
        set_project_worktree_config(&mut config, "missing", ProjectWorktreeConfig::default(),)
            .unwrap_err()
            .contains("not found")
    );
}
