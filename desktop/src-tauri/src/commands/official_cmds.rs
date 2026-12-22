//! Command group extracted from `commands.rs` (ADR-0095).

use super::*;

#[tauri::command]
pub fn official_status(state: Session) -> Result<OfficialStatus, String> {
    let config = load_config(&state)?;
    Ok(official_status_of(&config))
}

pub(crate) fn official_status_of(config: &config::AppConfig) -> OfficialStatus {
    OfficialStatus {
        signed_in: config.official.is_some(),
        username: config
            .official
            .as_ref()
            .map(|account| account.username.clone()),
        provider_id: official_slot(config),
        account_url: official::account_url(),
    }
}

/// The official API's prepaid wallet (ADR-0079).
///
/// This is not the customer-deployed server's credits (ADR-0077) — a device can
/// hold both at once — so the panel labels the two apart by name.
#[derive(Debug, Clone, Serialize)]
pub struct OfficialCredit {
    /// Prepaid money on the account.
    pub balance_usd: f64,
    /// Held against requests still in flight.
    pub reserved_usd: f64,
    /// What the relay will actually spend against: balance minus holds.
    pub available_usd: f64,
    /// The gateway's own verdict, which also folds in any quota ceiling.
    pub can_call: bool,
    /// Whether this deployment accepts redeem codes at all.
    pub redeem_enabled: bool,
    /// Newest movements first.
    pub entries: Vec<OfficialLedgerEntry>,
}

/// One movement of the official wallet.
#[derive(Debug, Clone, Serialize)]
pub struct OfficialLedgerEntry {
    pub amount_usd: f64,
    /// `manual`, `redeem`, `adjust`, or `crypto`.
    pub kind: String,
    pub note: Option<String>,
    /// RFC 3339, so the interface formats it in the device's locale.
    pub created_at: String,
}

/// Read the official account's balance and recent movements.
///
/// Needs a signed-in account: a key the user made on `cowbot.top` carries no
/// session, so the panel is not offered in that state.
#[tauri::command]
pub async fn official_credit(state: Session) -> Result<OfficialCredit, String> {
    let config = load_config(&state)?;
    let account = config
        .official
        .as_ref()
        .ok_or_else(|| "This device is not signed in to a CowBot account.".to_string())?;
    let client = official::OfficialClient::with_base(&account.base_url);
    let billing = client
        .billing(&account.session)
        .await
        .map_err(official_error)?;
    Ok(official_credit_of(billing))
}

/// Credit a redeem code to the official account and report the new balance.
///
/// The code is the credential here, so nothing else is asked for; the gateway's
/// refusal of unknown, used, and expired codes arrives as distinct errors the
/// panel words for itself.
#[tauri::command]
pub async fn official_redeem(state: Session, code: String) -> Result<OfficialCredit, String> {
    let code = code.trim().to_string();
    if code.is_empty() {
        return Err("Enter the redeem code.".to_string());
    }
    let config = load_config(&state)?;
    let account = config
        .official
        .as_ref()
        .ok_or_else(|| "This device is not signed in to a CowBot account.".to_string())?;
    let client = official::OfficialClient::with_base(&account.base_url);
    client
        .redeem(&account.session, &code)
        .await
        .map_err(official_error)?;
    // Re-read rather than trusting the redeem answer's single figure: the panel
    // shows holds, the ledger, and `can_call` too, and they change together.
    let billing = client
        .billing(&account.session)
        .await
        .map_err(official_error)?;
    Ok(official_credit_of(billing))
}

pub(crate) fn official_credit_of(billing: official::Billing) -> OfficialCredit {
    OfficialCredit {
        balance_usd: billing.balance_usd,
        reserved_usd: billing.reserved_usd,
        available_usd: billing.available_usd,
        can_call: billing.can_call,
        redeem_enabled: billing.redeem_enabled,
        entries: billing
            .ledger
            .data
            .into_iter()
            .map(|entry| OfficialLedgerEntry {
                amount_usd: entry.amount_usd,
                kind: entry.kind,
                note: entry.note,
                created_at: chrono::DateTime::from_timestamp_millis(entry.created_at)
                    .map(|at| at.to_rfc3339())
                    .unwrap_or_default(),
            })
            .collect(),
    }
}

/// Sign in with the account shared by `cowbot.top`, and set CowBot up with it.
///
/// The password is used here and dropped. What is written is the session, and
/// the provider this command creates — the key that provider holds is minted
/// once per device and never shown (ADR-0079).
#[tauri::command]
pub async fn official_sign_in(
    state: Session,
    username: String,
    password: String,
) -> Result<ModelSettings, String> {
    ensure_no_running_tasks(&state)?;
    let username = username.trim().to_string();
    if username.is_empty() {
        return Err("Enter your CowBot username.".to_string());
    }

    let client = official::OfficialClient::new();
    let signed_in = client
        .sign_in(&username, &password)
        .await
        .map_err(official_error)?;

    let mut config = load_config(&state)?;
    // A key is reused when this device still holds one the account lists as
    // active, so signing in again on the same computer does not litter the
    // account's key list with duplicates.
    let (key, key_id) = match reusable_official_key(&client, &config).await {
        Some((key, key_id)) => (key.clone(), key_id),
        None => {
            let created = client
                .create_key(&signed_in.session, &official::key_name())
                .await
                .map_err(official_error)?;
            (created.key.clone(), created.key_id())
        }
    };

    let models = client.models().await.map_err(official_error)?;
    let provider = official_provider(&signed_in, &models, &key, &config)?;
    let provider_id = provider.id.clone();
    upsert_official_provider(&mut config, provider);

    config.official = Some(config::OfficialAccount {
        session: signed_in.session.clone(),
        expires_at: signed_in.expires_at(),
        username: signed_in.user.username.clone(),
        user_id: signed_in.user.id,
        key_id,
        base_url: client.base_url().to_string(),
    });
    config.active_provider_id = Some(provider_id.clone());
    let config = persist_config(&state, config)?;

    let model = config
        .provider(&provider_id)
        .map(|provider| provider.model.clone())
        .unwrap_or_default();
    sync_following_conversations(&state, Some(provider_id), &model).await?;
    Ok(model_settings(&state, &config))
}

/// Sign out of the official account without touching the key.
///
/// The key stays on the account so signing back in on this device is instant and
/// its history stays continuous; removing it is [`official_remove_key`].
#[tauri::command]
pub async fn official_sign_out(state: Session) -> Result<ModelSettings, String> {
    ensure_no_running_tasks(&state)?;
    let config = load_config(&state)?;
    let provider_id = official_slot(&config);
    if provider_id.is_none() && config.official.is_none() {
        return Err("This device is not signed in to the CowBot API.".to_string());
    }
    // The provider holds the key and the model list; taking it out also moves
    // every conversation that was pinned to it, which is the half a sign-out
    // must not skip.
    if let Some(provider_id) = provider_id {
        detach_provider(&state, &provider_id).await?;
    }
    let mut config = load_config(&state)?;
    config.official = None;
    let config = persist_config(&state, config)?;
    Ok(model_settings(&state, &config))
}

/// Delete this device's key on the account and sign out.
///
/// Separate from sign-out because it is the only irreversible half: the account
/// loses a credential, and every other use of that key stops working.
#[tauri::command]
pub async fn official_remove_key(state: Session) -> Result<ModelSettings, String> {
    ensure_no_running_tasks(&state)?;
    let config = load_config(&state)?;
    let Some(account) = config.official.clone() else {
        return Err("This device is not signed in to the CowBot API.".to_string());
    };
    if let Some(key_id) = account.key_id {
        let client = official::OfficialClient::with_base(&account.base_url);
        // A key the account has already forgotten is the outcome this asks for,
        // so a missing one is not a failure.
        match client.delete_key(&account.session, key_id).await {
            Ok(()) | Err(official::OfficialError::Gone(_)) => {}
            Err(error) => return Err(official_error(error)),
        }
    }
    official_sign_out(state).await
}

pub(crate) fn official_error(error: official::OfficialError) -> String {
    // The card localizes the failure, and it needs to know which kind it was.
    // The message travels too, because the gateway knows things this build does
    // not; the code is the part the interface switches on.
    format!("official:{}:{error}", error.code())
}

/// Where the official provider lives in the configuration.
///
/// One slot serves both the account and a key the user made on the site, so a
/// switch between them keeps its id: conversations pinned to it survive.
pub(crate) fn official_slot(config: &config::AppConfig) -> Option<String> {
    config
        .providers
        .iter()
        .find(|provider| provider.source.is_official())
        .map(|provider| provider.id.clone())
}

/// Sign in to CowBot's relay with a key made on `cowbot.top`.
///
/// The account path needs a password and mints a key; this one asks for nothing
/// but the key, and arranges the provider around it the same way. The address,
/// protocol, and model list stay CowBot's, so nothing here is editable.
#[tauri::command]
pub async fn official_use_key(state: Session, api_key: String) -> Result<ModelSettings, String> {
    ensure_no_running_tasks(&state)?;
    let api_key = config::normalize_api_key(Some(&api_key))
        .ok_or_else(|| "Enter the API key you created on cowbot.top.".to_string())?;

    let mut config = load_config(&state)?;
    if config.official.is_some() {
        return Err(
            "This device is signed in to a CowBot account. Sign out before using a key."
                .to_string(),
        );
    }

    let client = official::OfficialClient::with_base(official::BASE_URL);
    client.verify_key(&api_key).await.map_err(official_error)?;
    let models = client.models().await.map_err(official_error)?;
    let provider_id = official_slot(&config).unwrap_or_else(|| "official-key".to_string());
    let provider = official_key_provider(&models, &api_key, &config, provider_id)?;
    let provider_id = provider.id.clone();
    upsert_official_provider(&mut config, provider);

    config.active_provider_id = Some(provider_id.clone());
    let config = persist_config(&state, config)?;

    let model = config
        .provider(&provider_id)
        .map(|provider| provider.model.clone())
        .unwrap_or_default();
    sync_following_conversations(&state, Some(provider_id), &model).await?;
    Ok(model_settings(&state, &config))
}

/// The stored key when the account still lists it as active.
pub(crate) async fn reusable_official_key(
    client: &official::OfficialClient,
    config: &config::AppConfig,
) -> Option<(String, Option<i64>)> {
    let account = config.official.as_ref()?;
    let provider = config
        .providers
        .iter()
        .find(|provider| provider.source.is_account())?;
    let key = provider.api_key.clone()?;
    let keys = client.keys(&account.session).await.ok()?;
    let listed = keys
        .iter()
        .find(|listed| listed.id.is_some() && listed.id == account.key_id)?;
    listed.is_active().then_some((key, account.key_id))
}

/// The metadata every model of CowBot's relay carries.
pub(crate) fn official_metadata(
    models: &[official::OfficialModel],
) -> BTreeMap<String, config::ModelMetadata> {
    models
        .iter()
        .map(|model| (model.id.clone(), model.metadata()))
        .collect()
}

pub(crate) fn official_model_ids(models: &[official::OfficialModel]) -> Vec<String> {
    models.iter().map(|model| model.id.clone()).collect()
}

/// A provider that points at the official relay for this account.
///
/// The id is the slot's existing one when there is one, so signing in after a
/// key-only session replaces the provider in place and every conversation
/// pinned to it keeps working (ADR-0079).
pub(crate) fn official_provider(
    signed_in: &official::SignIn,
    models: &[official::OfficialModel],
    key: &str,
    config: &config::AppConfig,
) -> Result<config::ProviderConfig, String> {
    let id = official_slot(config)
        .unwrap_or_else(|| config::AppConfig::official_provider_id(signed_in.user.id));
    let model_ids = official_model_ids(models);
    let model = config
        .provider(&id)
        .map(|provider| provider.model.clone())
        .or_else(|| model_ids.first().cloned())
        .ok_or_else(|| "The CowBot API reported no models.".to_string())?;

    config::make_official_provider(
        id,
        "CowBot",
        config::ProviderProtocol::OpenAi,
        &official::relay_url(),
        &model_ids,
        &model,
        Some(key),
        official_metadata(models),
    )
}

/// A provider for CowBot's relay that holds a key the user made on the site.
pub(crate) fn official_key_provider(
    models: &[official::OfficialModel],
    key: &str,
    config: &config::AppConfig,
    id: String,
) -> Result<config::ProviderConfig, String> {
    let model_ids = official_model_ids(models);
    let model = config
        .provider(&id)
        .map(|provider| provider.model.clone())
        .or_else(|| model_ids.first().cloned())
        .ok_or_else(|| "The CowBot API reported no models.".to_string())?;

    config::make_official_key_provider(
        id,
        "CowBot",
        config::ProviderProtocol::OpenAi,
        &official::relay_url(),
        &model_ids,
        &model,
        Some(key),
        official_metadata(models),
    )
}

/// Insert or replace the official provider, keeping the account's single entry.
pub(crate) fn upsert_official_provider(
    config: &mut config::AppConfig,
    provider: config::ProviderConfig,
) {
    config
        .providers
        .retain(|existing| !existing.source.is_official());
    config.providers.push(provider);
}

/// Select the provider used for crew runs; `None` selects the offline mock.
#[tauri::command]
pub async fn activate_model_provider(
    state: Session,
    provider_id: Option<String>,
) -> Result<ModelSettings, String> {
    let mut config = load_config(&state)?;
    match provider_id.as_deref() {
        Some(id) => {
            if config.providers.iter().all(|provider| provider.id != id) {
                return Err(format!("provider '{id}' was not found"));
            }
            // A provider list is one device file, so a choice made in one window
            // is the device's choice and `persist_config` hands the rebuilt
            // provider to every open window (ADR-0089).
            config.active_provider_id = Some(id.to_string());
        }
        None => config.active_provider_id = None,
    }

    let config = persist_config(&state, config)?;
    let snapshot = config
        .active_provider()
        .map(|provider| (provider.id.clone(), provider.model.clone()));
    let (provider_id, model) = match snapshot {
        Some((provider_id, model)) => (Some(provider_id), model),
        None => (None, state.runtime_model().1),
    };
    sync_following_conversations(&state, provider_id, &model).await?;
    Ok(model_settings(&state, &config))
}

/// First-run onboarding state for the desktop.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingState {
    pub completed: bool,
    /// Absolute path of the workspace database the app opened.
    pub database: String,
    /// Folder that holds workspace databases.
    pub database_dir: String,
}

pub(crate) fn onboarding_state(
    config: &config::AppConfig,
    state: &WindowSession,
) -> OnboardingState {
    OnboardingState {
        completed: config.onboarding_completed,
        database: state.database_path.display().to_string(),
        database_dir: state.database_dir.display().to_string(),
    }
}
