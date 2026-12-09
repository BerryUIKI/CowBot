//! Server configuration.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use cowbot_llm::{
    AnthropicProvider, LlmProvider, MockLlmProvider, OpenAiCompatibleProvider, ResponsesProvider,
};

/// Wire protocol a server-side provider speaks, mirroring the desktop's three
/// (ADR-0016, ADR-0021).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerLlmProtocol {
    /// OpenAI Chat Completions, and every endpoint that speaks it.
    OpenAiChat,
    /// Anthropic Messages.
    Anthropic,
    /// OpenAI Responses (Codex-style endpoints).
    OpenAiResponses,
    /// A provider that echoes the prompt, for a deployment without a key and
    /// for the tests that exercise the executor.
    Mock,
}

impl ServerLlmProtocol {
    /// Parse the value of `COWBOT_SERVER_LLM_PROTOCOL`.
    ///
    /// Accepts the names this crate documents, so an operator who reads
    /// `docs/SERVER.md` and types what it says is not punished for it.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "openai-chat" | "openai" => Ok(Self::OpenAiChat),
            "anthropic" => Ok(Self::Anthropic),
            "openai-responses" | "responses" => Ok(Self::OpenAiResponses),
            "mock" => Ok(Self::Mock),
            other => Err(format!(
                "COWBOT_SERVER_LLM_PROTOCOL is not a known protocol: '{other}' \
                 (expected openai-chat, anthropic, openai-responses, or mock)"
            )),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenAiChat => "openai-chat",
            Self::Anthropic => "anthropic",
            Self::OpenAiResponses => "openai-responses",
            Self::Mock => "mock",
        }
    }
}

/// The LLM a server deployment answers channel turns with (ADR-0055).
///
/// Absent means the server posts messages but runs no turn, which is exactly
/// what a server did before this existed: a client sees its message stored and
/// no answer arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerLlmConfig {
    pub protocol: ServerLlmProtocol,
    /// Endpoint base URL. Unused by [`ServerLlmProtocol::Mock`].
    pub base_url: Option<String>,
    /// Stored so the deployment can rotate it in its environment; the server
    /// never writes it anywhere or returns it from an API.
    pub api_key: Option<String>,
    pub model: String,
    /// Context window the endpoint advertises for `model`, if the operator
    /// knows it.
    ///
    /// A conversation's capacity check needs this and the server has no model
    /// catalogue of its own, so it is configuration rather than discovery. Left
    /// unset, the check is skipped and a full branch surfaces as a turn failure
    /// instead of a skip — the same degraded behavior a group has when the
    /// desktop passes no window.
    pub context_window: Option<u32>,
    /// Output limit the endpoint advertises for `model`, subtracted from the
    /// window when computing what a turn may use.
    pub max_output_tokens: Option<u32>,
}

impl ServerLlmConfig {
    /// Build the configured LLM, or `None` when the deployment configures none.
    ///
    /// The four variables are all-or-nothing: setting only some of them is a
    /// configuration error rather than a silent fallback, the same rule the
    /// rest of this struct applies to a mistyped value.
    pub fn from_env() -> Result<Option<Self>, String> {
        let context_window = parse_optional_number(
            "COWBOT_SERVER_LLM_CONTEXT_WINDOW",
            read("COWBOT_SERVER_LLM_CONTEXT_WINDOW"),
        )?;
        let max_output_tokens = parse_optional_number(
            "COWBOT_SERVER_LLM_MAX_OUTPUT_TOKENS",
            read("COWBOT_SERVER_LLM_MAX_OUTPUT_TOKENS"),
        )?;
        Self::from_values(
            read("COWBOT_SERVER_LLM_PROTOCOL"),
            read("COWBOT_SERVER_LLM_BASE_URL"),
            read("COWBOT_SERVER_LLM_API_KEY"),
            read("COWBOT_SERVER_LLM_MODEL"),
            context_window,
            max_output_tokens,
        )
    }

    /// The pure part of [`Self::from_env`], so the rule can be tested without
    /// mutating the process environment.
    pub fn from_values(
        protocol: Option<String>,
        base_url: Option<String>,
        api_key: Option<String>,
        model: Option<String>,
        context_window: Option<u32>,
        max_output_tokens: Option<u32>,
    ) -> Result<Option<Self>, String> {
        if protocol.is_none() && base_url.is_none() && api_key.is_none() && model.is_none() {
            return Ok(None);
        }

        let protocol = protocol.ok_or_else(|| {
            "COWBOT_SERVER_LLM_PROTOCOL is required when any other COWBOT_SERVER_LLM_* \
             variable is set"
                .to_string()
        })?;
        let protocol = ServerLlmProtocol::parse(&protocol)?;

        // A mock needs no endpoint and no model: it answers whatever it is
        // asked, so requiring either would make the one configuration that
        // works without a key the hardest to set up.
        if protocol == ServerLlmProtocol::Mock {
            return Ok(Some(Self {
                protocol,
                base_url,
                api_key,
                model: model.unwrap_or_else(|| "mock".to_string()),
                context_window,
                max_output_tokens,
            }));
        }

        let base_url = base_url.ok_or_else(|| {
            "COWBOT_SERVER_LLM_BASE_URL is required for a remote provider".to_string()
        })?;
        let model = model.ok_or_else(|| {
            "COWBOT_SERVER_LLM_MODEL is required for a remote provider".to_string()
        })?;
        Ok(Some(Self {
            protocol,
            base_url: Some(base_url),
            api_key,
            model,
            context_window,
            max_output_tokens,
        }))
    }

    /// Build the provider this configuration describes.
    ///
    /// The four clients are the same ones the desktop builds for its own saved
    /// providers (ADR-0021), so a deployment and a desktop talk to an endpoint
    /// identically.
    pub fn provider(&self) -> Arc<dyn LlmProvider> {
        match self.protocol {
            ServerLlmProtocol::OpenAiChat => Arc::new(OpenAiCompatibleProvider::new(
                self.base_url.clone().unwrap_or_default(),
                self.api_key.clone(),
            )),
            ServerLlmProtocol::Anthropic => Arc::new(AnthropicProvider::new(
                self.base_url.clone().unwrap_or_default(),
                self.api_key.clone(),
            )),
            ServerLlmProtocol::OpenAiResponses => Arc::new(ResponsesProvider::new(
                self.base_url.clone().unwrap_or_default(),
                self.api_key.clone(),
            )),
            ServerLlmProtocol::Mock => Arc::new(MockLlmProvider::echo()),
        }
    }
}

fn read(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Parse an optional numeric variable, naming it in the error.
///
/// A value that does not parse stops the server for the same reason every other
/// setting does: a mistyped window would silently disable the capacity check,
/// and the operator would have no way to notice.
fn parse_optional_number(name: &str, value: Option<String>) -> Result<Option<u32>, String> {
    match value {
        None => Ok(None),
        Some(raw) => raw
            .parse()
            .map(Some)
            .map_err(|_| format!("{name} is not a number: '{raw}'")),
    }
}

/// The deployment profile.
///
/// A self-hosted deployment keeps every behaviour it had. The hosted profile
/// turns on the public registration route and charges turns against account
/// credits. The binary is the same; a profile is configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServerProfile {
    #[default]
    SelfHosted,
    Hosted,
}

impl ServerProfile {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "self-hosted" | "selfhosted" | "self" => Ok(Self::SelfHosted),
            "hosted" => Ok(Self::Hosted),
            other => Err(format!(
                "COWBOT_SERVER_PROFILE is not a known profile: '{other}' \
                 (expected self-hosted or hosted)"
            )),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SelfHosted => "self-hosted",
            Self::Hosted => "hosted",
        }
    }

    pub fn is_hosted(&self) -> bool {
        matches!(self, Self::Hosted)
    }
}

/// Everything the server needs to start.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// The SQLite database the server owns. The server is the only writer.
    pub database: PathBuf,
    /// The address to listen on.
    pub address: SocketAddr,
    /// Name given to the owner account created on an empty database.
    pub owner_name: String,
    /// Email the owner signs in with.
    pub owner_email: String,
    /// Workspace created on an empty database.
    pub workspace_name: String,
    /// How long a session stays valid before the user must sign in again.
    pub session_hours: i64,
    /// Failed sign-ins allowed per window from one source before the server
    /// starts refusing them.
    pub login_attempts: u32,
    /// Length of the rate-limiting window, in seconds.
    pub login_window_secs: i64,
    /// Directory the server's file tools are rooted at, and where a sandbox
    /// program runs. Created on start when the LLM is configured.
    ///
    /// A server has no "user project folder", so a turn that writes a file must
    /// be confined to a directory the server owns (ADR-0055).
    pub workspace_dir: PathBuf,
    /// How long an approval may wait for a person, in seconds (ADR-0060).
    ///
    /// Fifteen minutes rather than the desktop's five: an IM approval reaches
    /// somebody's phone, and five minutes is one meeting away from expiring. An
    /// approval that lapses mid-thought is a tool call denied for no reason the
    /// person can see.
    pub approval_timeout_secs: u64,
    /// The LLM that answers channel turns; `None` runs none.
    pub llm: Option<ServerLlmConfig>,
    /// The deployment profile: a self-hosted team server or the hosted one.
    pub profile: ServerProfile,
    /// Trial credit granted at registration, in micro-USD. Hosted only.
    pub signup_bonus_uc: i64,
    /// A price table for turn billing. Empty means no turn is charged.
    pub pricing: cowbot_core::credit::PriceTable,
    /// Whether the public registration route is open.
    pub registration_enabled: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            database: PathBuf::from("cowbot-server.db"),
            address: "127.0.0.1:8787"
                .parse()
                .expect("the default listen address parses"),
            owner_name: "Owner".to_string(),
            owner_email: "owner@cowbot.local".to_string(),
            workspace_name: "Team Workspace".to_string(),
            session_hours: 24 * 14,
            login_attempts: 10,
            login_window_secs: 15 * 60,
            workspace_dir: PathBuf::from("cowbot-workspace"),
            approval_timeout_secs: 900,
            llm: None,
            profile: ServerProfile::SelfHosted,
            signup_bonus_uc: 0,
            pricing: cowbot_core::credit::PriceTable::default(),
            registration_enabled: false,
        }
    }
}

impl ServerConfig {
    /// Read the environment variables a container deployment sets.
    ///
    /// Every setting has a default that keeps a single-machine trial working,
    /// and a value that does not parse is an error rather than a silent
    /// fallback — a mistyped listen address should stop the server, not move it
    /// somewhere unexpected.
    ///
    /// | Variable | Default |
    /// | --- | --- |
    /// | `COWBOT_SERVER_DATABASE` | `cowbot-server.db` |
    /// | `COWBOT_SERVER_ADDRESS` | `127.0.0.1:8787` |
    /// | `COWBOT_SERVER_OWNER_NAME` | `Owner` |
    /// | `COWBOT_SERVER_OWNER_EMAIL` | `owner@cowbot.local` |
    /// | `COWBOT_SERVER_WORKSPACE` | `Team Workspace` |
    /// | `COWBOT_SERVER_SESSION_HOURS` | `336` |
    /// | `COWBOT_SERVER_LOGIN_ATTEMPTS` | `10` |
    /// | `COWBOT_SERVER_LOGIN_WINDOW_SECS` | `900` |
    /// | `COWBOT_SERVER_WORKSPACE_DIR` | `cowbot-workspace` |
    /// | `COWBOT_SERVER_APPROVAL_TIMEOUT_SECS` | `900` |
    /// | `COWBOT_SERVER_PROFILE` | `self-hosted` |
    /// | `COWBOT_SERVER_SIGNUP_BONUS_USD` | `0` |
    /// | `COWBOT_SERVER_REGISTRATION_ENABLED` | `false` (`true` on the hosted profile) |
    /// | `COWBOT_SERVER_PRICING_FILE` | none (no turn is charged) |
    ///
    /// The four `COWBOT_SERVER_LLM_*` variables are read by
    /// [`ServerLlmConfig::from_env`] and are all-or-nothing: none of them set
    /// means the server runs no turn (ADR-0055).
    pub fn from_env() -> Result<Self, String> {
        let mut config = Self::default();
        if let Ok(value) = std::env::var("COWBOT_SERVER_DATABASE") {
            config.database = PathBuf::from(value);
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_ADDRESS") {
            config.address = value
                .parse()
                .map_err(|_| format!("COWBOT_SERVER_ADDRESS is not a socket address: '{value}'"))?;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_OWNER_NAME") {
            config.owner_name = value;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_OWNER_EMAIL") {
            config.owner_email = value;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_WORKSPACE") {
            config.workspace_name = value;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_SESSION_HOURS") {
            config.session_hours = value
                .parse()
                .map_err(|_| format!("COWBOT_SERVER_SESSION_HOURS is not a number: '{value}'"))?;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_LOGIN_ATTEMPTS") {
            config.login_attempts = value
                .parse()
                .map_err(|_| format!("COWBOT_SERVER_LOGIN_ATTEMPTS is not a number: '{value}'"))?;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_LOGIN_WINDOW_SECS") {
            config.login_window_secs = value.parse().map_err(|_| {
                format!("COWBOT_SERVER_LOGIN_WINDOW_SECS is not a number: '{value}'")
            })?;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_WORKSPACE_DIR") {
            config.workspace_dir = PathBuf::from(value);
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_APPROVAL_TIMEOUT_SECS") {
            config.approval_timeout_secs = value.parse().map_err(|_| {
                format!("COWBOT_SERVER_APPROVAL_TIMEOUT_SECS is not a number: '{value}'")
            })?;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_PROFILE") {
            config.profile = ServerProfile::parse(&value)?;
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_SIGNUP_BONUS_USD") {
            let usd: f64 = value.parse().map_err(|_| {
                format!("COWBOT_SERVER_SIGNUP_BONUS_USD is not a number: '{value}'")
            })?;
            config.signup_bonus_uc = cowbot_core::credit::usd_to_micro(usd.max(0.0));
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_REGISTRATION_ENABLED") {
            config.registration_enabled = matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            );
        }
        if let Ok(value) = std::env::var("COWBOT_SERVER_PRICING_FILE") {
            config.pricing = load_pricing_file(&PathBuf::from(value))?;
        }
        // The hosted profile is a self-describing deployment: open registration
        // and a trial grant are what makes it the official server rather than a
        // team server. An explicit switch always wins.
        if config.profile.is_hosted()
            && std::env::var("COWBOT_SERVER_REGISTRATION_ENABLED").is_err()
        {
            config.registration_enabled = true;
        }
        config.llm = ServerLlmConfig::from_env()?;
        config.validate_pricing()?;
        Ok(config)
    }

    fn validate_pricing(&self) -> Result<(), String> {
        if let Some(llm) = self.llm.as_ref().filter(|_| self.profile.is_hosted()) {
            require_model_price(&self.pricing, &llm.model)?;
        }
        Ok(())
    }
}

/// Both startup and hosted conversation replies must reject unpriced models.
pub(crate) fn require_model_price(
    prices: &cowbot_core::credit::PriceTable,
    model: &str,
) -> Result<(), String> {
    if prices.get(model).is_some_and(|price| {
        price.input_per_mtok.is_finite()
            && price.input_per_mtok > 0.0
            && price.output_per_mtok.is_finite()
            && price.output_per_mtok > 0.0
            && price
                .cached_per_mtok
                .is_none_or(|rate| rate.is_finite() && rate >= 0.0)
    }) {
        Ok(())
    } else {
        Err(format!(
            "hosted model '{model}' requires a valid entry in COWBOT_SERVER_PRICING_FILE \
             (positive input and output rates; optional nonnegative cached rate)"
        ))
    }
}

/// Read a `pricing.json` table: model name to `{input, output, cached}` in USD
/// per million tokens.
///
/// The shape mirrors the gateway's (`D:\dev\api-cowbot` docs), so an operator
/// copies its price table rather than rewriting it. A missing file is an empty
/// table rather than an error; a malformed one stops the server.
fn load_pricing_file(path: &std::path::Path) -> Result<cowbot_core::credit::PriceTable, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(cowbot_core::credit::PriceTable::default())
        }
        Err(error) => {
            return Err(format!(
                "COWBOT_SERVER_PRICING_FILE could not be read ({}): {error}",
                path.display()
            ))
        }
    };
    parse_pricing(&text).map_err(|error| {
        format!(
            "COWBOT_SERVER_PRICING_FILE is not a price table ({}): {error}",
            path.display()
        )
    })
}

/// Parse the price-table JSON. Exposed for tests that must not touch the disk.
pub fn parse_pricing(text: &str) -> Result<cowbot_core::credit::PriceTable, String> {
    use cowbot_core::credit::ModelPrice;
    use std::collections::BTreeMap;

    #[derive(serde::Deserialize)]
    struct Row {
        input: f64,
        output: f64,
        #[serde(default)]
        cached: Option<f64>,
    }

    let raw: BTreeMap<String, Row> =
        serde_json::from_str(text).map_err(|error| error.to_string())?;
    let mut models = BTreeMap::new();
    for (name, row) in raw {
        models.insert(
            name,
            ModelPrice {
                input_per_mtok: row.input,
                output_per_mtok: row.output,
                cached_per_mtok: row.cached,
            },
        );
    }
    Ok(cowbot_core::credit::PriceTable::new(models))
}

#[cfg(test)]
mod tests {
    #[test]
    fn hosted_startup_requires_a_valid_price_for_the_configured_model() {
        let mut config = ServerConfig {
            profile: ServerProfile::Hosted,
            llm: Some(ServerLlmConfig {
                protocol: ServerLlmProtocol::Mock,
                base_url: None,
                api_key: None,
                model: "mock".into(),
                context_window: None,
                max_output_tokens: None,
            }),
            ..ServerConfig::default()
        };
        for table in [
            "{}",
            r#"{"other":{"input":1,"output":2}}"#,
            r#"{"mock":{"input":0,"output":0}}"#,
            r#"{"mock":{"input":1,"output":-2}}"#,
            r#"{"mock":{"input":1,"output":2,"cached":-1}}"#,
        ] {
            config.pricing = parse_pricing(table).unwrap();
            let error = config.validate_pricing().unwrap_err();
            assert!(error.contains("'mock'") && error.contains("COWBOT_SERVER_PRICING_FILE"));
        }
        config.pricing = parse_pricing(r#"{"mock":{"input":1,"output":2,"cached":0}}"#).unwrap();
        config.validate_pricing().unwrap();
        config.pricing = Default::default();
        config.profile = ServerProfile::SelfHosted;
        config.validate_pricing().unwrap();
        config.profile = ServerProfile::Hosted;
        config.llm = None;
        config.validate_pricing().unwrap();
    }

    use super::*;

    #[test]
    fn the_defaults_keep_a_single_machine_trial_working() {
        let config = ServerConfig::default();
        assert_eq!(config.database, PathBuf::from("cowbot-server.db"));
        assert_eq!(config.address.port(), 8787);
        assert_eq!(config.session_hours, 24 * 14);
        // The default binds to loopback, so a fresh deployment is not exposed.
        assert!(config.address.ip().is_loopback());
    }

    #[test]
    fn a_mistyped_address_is_an_error_rather_than_a_silent_default() {
        // The parse path itself; the environment read is exercised by the
        // server's start-up test.
        let parsed = "not-an-address".parse::<SocketAddr>();
        assert!(parsed.is_err());
    }

    #[test]
    fn no_llm_variables_means_no_turn_execution() {
        // The regression that matters most: a deployment that sets none of the
        // four variables behaves exactly as it did before the executor existed.
        let config = ServerLlmConfig::from_values(None, None, None, None, None, None).unwrap();
        assert!(config.is_none());
    }

    #[test]
    fn a_partial_llm_configuration_is_an_error() {
        // A remote provider with no endpoint or no model would otherwise run
        // turns that fail on every request; refuse to start instead.
        let missing_endpoint = ServerLlmConfig::from_values(
            Some("openai-chat".into()),
            None,
            Some("key".into()),
            Some("gpt-4o".into()),
            None,
            None,
        );
        assert!(missing_endpoint.unwrap_err().contains("BASE_URL"));

        let missing_model = ServerLlmConfig::from_values(
            Some("openai-chat".into()),
            Some("http://x".into()),
            None,
            None,
            None,
            None,
        );
        assert!(missing_model.unwrap_err().contains("MODEL"));

        let missing_protocol = ServerLlmConfig::from_values(
            None,
            Some("http://x".into()),
            None,
            Some("m".into()),
            None,
            None,
        );
        assert!(missing_protocol.unwrap_err().contains("PROTOCOL"));
    }

    #[test]
    fn a_mock_needs_neither_endpoint_nor_model() {
        // The only configuration that runs without a key, and therefore the one
        // every executor test uses.
        let config =
            ServerLlmConfig::from_values(Some("mock".into()), None, None, None, None, None)
                .unwrap()
                .expect("a mock is a configured LLM");
        assert_eq!(config.protocol, ServerLlmProtocol::Mock);
        assert_eq!(config.model, "mock");
        assert!(config.base_url.is_none());
    }

    #[test]
    fn a_declared_window_reaches_the_capacity_check() {
        // Without this the server cannot enforce a budget at all: the service
        // skips the check when the caller passes no window, so an operator who
        // sets these two variables is the only way a server turn is bounded.
        let config = ServerLlmConfig::from_values(
            Some("openai-chat".into()),
            Some("https://api.openai.com/v1".into()),
            Some("key".into()),
            Some("gpt-4o".into()),
            Some(128_000),
            Some(4_096),
        )
        .unwrap()
        .expect("a configured LLM");
        assert_eq!(config.context_window, Some(128_000));
        assert_eq!(config.max_output_tokens, Some(4_096));
    }

    #[test]
    fn a_mistyped_window_is_an_error_rather_than_a_silent_skip() {
        // A window that quietly fails to parse would disable the capacity
        // check without the operator noticing.
        let error = parse_optional_number("COWBOT_SERVER_LLM_CONTEXT_WINDOW", Some("128k".into()))
            .unwrap_err();
        assert!(error.contains("128k"));
        assert!(error.contains("COWBOT_SERVER_LLM_CONTEXT_WINDOW"));
        assert_eq!(parse_optional_number("X", None).unwrap(), None);
    }

    #[test]
    fn a_remote_provider_keeps_the_endpoint_and_model_it_was_given() {
        let config = ServerLlmConfig::from_values(
            Some("Anthropic".into()),
            Some("https://api.anthropic.com/v1".into()),
            Some("secret".into()),
            Some("claude-sonnet-5-5".into()),
            None,
            None,
        )
        .unwrap()
        .expect("a remote provider is a configured LLM");
        assert_eq!(config.protocol, ServerLlmProtocol::Anthropic);
        assert_eq!(config.model, "claude-sonnet-5-5");
        assert_eq!(
            config.base_url.as_deref(),
            Some("https://api.anthropic.com/v1")
        );
        // The key stays available to the builder but is never serialised; this
        // assertion pins that it survives the parse rather than the default.
        assert_eq!(config.api_key.as_deref(), Some("secret"));
    }

    #[test]
    fn a_profile_names_what_is_accepted() {
        assert_eq!(
            ServerProfile::parse("hosted").unwrap(),
            ServerProfile::Hosted
        );
        assert_eq!(
            ServerProfile::parse(" Self-Hosted ").unwrap(),
            ServerProfile::SelfHosted
        );
        assert!(ServerProfile::parse("saas").unwrap_err().contains("hosted"));
    }

    #[test]
    fn a_price_table_parses_the_gateway_shape() {
        // The same JSON the api-cowbot gateway documents, so an operator can
        // copy its price file instead of inventing one.
        let table = parse_pricing(
            r#"{
                "cheap": { "input": 0.27, "output": 1.1, "cached": 0.07 },
                "plain": { "input": 2, "output": 8 }
            }"#,
        )
        .unwrap();
        let cheap = table.price_for("cheap");
        assert!((cheap.input_per_mtok - 0.27).abs() < 1e-9);
        assert_eq!(cheap.cached_per_mtok, Some(0.07));
        let plain = table.price_for("plain");
        assert_eq!(plain.output_per_mtok, 8.0);
        assert_eq!(plain.cached_per_mtok, None);
        // An unlisted model is free unless the deployment sets a default.
        assert_eq!(table.price_for("absent").input_per_mtok, 0.0);
        // Malformed JSON is an error rather than an empty table.
        assert!(parse_pricing("[]").is_err());
    }

    #[test]
    fn an_unknown_protocol_names_what_is_accepted() {
        let error =
            ServerLlmConfig::from_values(Some("gemini".into()), None, None, None, None, None)
                .unwrap_err();
        assert!(error.contains("gemini"));
        assert!(error.contains("openai-chat"));
        assert!(error.contains("mock"));
    }

    #[test]
    fn protocol_names_round_trip() {
        for protocol in [
            ServerLlmProtocol::OpenAiChat,
            ServerLlmProtocol::Anthropic,
            ServerLlmProtocol::OpenAiResponses,
            ServerLlmProtocol::Mock,
        ] {
            assert_eq!(
                ServerLlmProtocol::parse(protocol.as_str()).unwrap(),
                protocol
            );
        }
        // A short alias an operator is likely to type.
        assert_eq!(
            ServerLlmProtocol::parse("responses").unwrap(),
            ServerLlmProtocol::OpenAiResponses
        );
        assert_eq!(
            ServerLlmProtocol::parse("openai").unwrap(),
            ServerLlmProtocol::OpenAiChat
        );
    }
}
