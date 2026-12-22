//! `cowbot-server`: the self-hosted team-mode server.
//!
//! Starts the HTTP API over a SQLite database. On an empty database it creates
//! the owner account and prints its password once; the operator changes it
//! from the first session. On an existing database it starts unchanged.

use std::sync::Arc;

use cowbot_server::auth::AuthService;
use cowbot_server::config::ServerConfig;
use cowbot_server::{app, AppState};
use cowbot_store::Store;

/// A generated owner password, long enough for the server's own minimum.
fn generated_password() -> String {
    use argon2::password_hash::rand_core::{OsRng, RngCore};
    let mut bytes = [0u8; 18];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cowbot_server=info,tower_http=info".into()),
        )
        .init();

    // A container sets the environment; a local run falls back to the defaults.
    let config = match ServerConfig::from_env() {
        Ok(config) => config,
        Err(message) => {
            eprintln!("configuration error: {message}");
            std::process::exit(2);
        }
    };
    let store = Store::connect(&config.database).await?;
    store.migrate().await?;
    // A run row still marked `running` belongs to a process that exited before
    // finishing it; left alone it holds the history on Running forever (#370).
    match store.finish_interrupted_automation_runs().await {
        Ok(0) => {}
        Ok(failed) => tracing::info!(failed, "Marked interrupted automation runs as failed"),
        Err(error) => tracing::warn!(%error, "Could not reconcile interrupted automation runs"),
    }

    // Expire approvals a previous process left pending. The desktop does this on
    // open and the server never did, so a row whose waiting turn died stayed
    // actionable: a card left in an IM could still be tapped into a decision that
    // woke nobody (ADR-0060).
    match store.list_workspaces().await {
        Ok(workspaces) => {
            for workspace in workspaces {
                let service = cowbot_service::ApprovalService::new(
                    store.clone(),
                    cowbot_bus::EventBus::default_bus(),
                    workspace.id.clone(),
                );
                match service.reconcile_on_startup().await {
                    Ok(0) => {}
                    Ok(expired) => {
                        tracing::info!(expired, "Expired approvals left pending by an earlier run")
                    }
                    Err(error) => {
                        // A database fault here must not stop the server: the
                        // approvals stay pending, which is the state it found.
                        tracing::warn!(%error, "Could not expire leftover approvals")
                    }
                }
            }
        }
        Err(error) => tracing::warn!(%error, "Could not list workspaces to expire approvals"),
    }

    let auth = Arc::new(AuthService::new(store.clone(), config.clone()));
    let password = generated_password();
    if let Some(owner) = auth.bootstrap(&password).await? {
        // Printed once: the server has no mail delivery, and the operator needs
        // a way in on a fresh deployment.
        println!("Created owner account {}", owner.email);
        println!("  password: {password}");
        println!("  Change it from POST /api/v1/auth/password after signing in.");
    }

    let state = AppState::new(store.clone(), auth, cowbot_bus::EventBus::default_bus());
    // Hosted model pricing was validated before opening the database (ADR-0077).
    let credits = if config.profile.is_hosted() && config.llm.is_some() {
        cowbot_service::CreditService::new(
            store.clone(),
            cowbot_service::CreditPolicy::Enforced,
            config.pricing.clone(),
        )
    } else {
        cowbot_service::CreditService::free(store.clone())
    };
    tracing::info!(
        profile = config.profile.as_str(),
        charging = credits.policy().is_enforced(),
        registration = config.registration_enabled,
        "Credit billing"
    );
    let state = state
        .with_config(std::sync::Arc::new(config.clone()))
        .with_credits(credits.clone());
    // The running integrations outlive this scope so a later stop control could
    // reach them; nothing holds a lock while the server serves requests.
    let integrations = tokio::sync::Mutex::new(None);
    let state = match &config.llm {
        Some(llm) => {
            let executor = cowbot_server::TurnExecutor::with_approval_timeout(
                store.clone(),
                state.bus.clone(),
                llm,
                &config.workspace_dir,
                std::time::Duration::from_secs(config.approval_timeout_secs),
                config.profile,
            )
            .await?
            .with_credits(credits);
            tracing::info!(
                protocol = llm.protocol.as_str(),
                model = %llm.model,
                workspace_dir = %config.workspace_dir.display(),
                "Server will answer channel turns"
            );
            // A bot has to be running before anyone messages it, so the
            // integrations start here rather than from a route. They are only
            // started when a provider exists: a bot that stores a question and
            // never answers is worse than one that is not running, because the
            // IM user sees their message accepted and waits (ADR-0057).
            //
            // The handles are kept for the life of the process. Dropping one does
            // not stop the tasks — the cancel signal is owned, not a guard — but
            // a handle that is reachable is one an operator-facing stop control
            // could later act on.
            match cowbot_server::integration_startup::start_all(
                &store,
                &state.bus,
                executor.clone(),
            )
            .await
            {
                Ok(started) => {
                    *integrations.lock().await = Some(started);
                }
                Err(error) => {
                    // A database read that fails here must not stop the HTTP
                    // surface: a server that cannot start its bots still serves
                    // the workspace.
                    tracing::warn!(%error, "IM integrations did not start");
                }
            }
            // Scheduled automations tick in this process for the same reason
            // the integrations start here: a clock the server owns, with the
            // provider it was configured with (ADR-0090).
            let automations = cowbot_server::automations::engine(
                store.clone(),
                state.bus.clone(),
                executor.clone(),
            );
            let automation_ticks = cowbot_server::automations::spawn_ticker(automations);
            tracing::info!(
                interval_secs = cowbot_server::automations::TICK_INTERVAL.as_secs(),
                "Scheduled automations will be checked on an interval"
            );
            let _ = &automation_ticks;
            state.with_turns(executor)
        }
        None => {
            tracing::info!(
                "No COWBOT_SERVER_LLM_* variables set: channel turns are stored but not answered, \
                 so no IM integration is started either"
            );
            state
        }
    };
    let listener = tokio::net::TcpListener::bind(config.address).await?;
    tracing::info!(
        address = %config.address,
        database = %config.database.display(),
        "CowBot server listening"
    );
    axum::serve(
        listener,
        app(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}
