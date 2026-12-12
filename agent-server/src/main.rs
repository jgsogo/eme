//! Executable entry point for the agent platform HTTP service.

#[path = "main/args.rs"]
mod args;
#[path = "main/auth_middleware.rs"]
mod auth_middleware;
#[rustfmt::skip]
#[path = "main/configured_agent_resolver.rs"]
mod configured_agent_resolver;
#[path = "main/console.rs"]
mod console;
#[path = "main/console_event_sink.rs"]
mod console_event_sink;
#[path = "main/media_integration.rs"]
mod media_integration;
#[path = "main/recovery.rs"]
mod recovery;
mod telegram;

use std::{str::FromStr, sync::Arc, time::Duration};

use actix_web::{App, HttpServer, middleware, web};
use agent_server::{LanInvitationConfig, auth::TelegramAuth};
use agent_service::{AgentRuntimeExecutor, FamilyService, RunManager};
use agent_storage::{
    FamilyInvitationStore, FamilyStore, FileUserIdentityStore, ModelCatalogOverrideStore,
    SqliteConversationStore, SqliteExecutionStore, SqliteFamilyStore,
    SqliteModelCatalogOverrideStore, UserId, UserIdentityStore,
};
use anyhow::{Context, Result};
use clap::Parser;
use meal_planner::{MealPlannerConfig, MealPlannerStore};
use tasks_tool::{TaskRegistry, TaskScheduler};
use telegram_tool::TelegramGateway;
use tracing::{error, info, warn};

use args::Args;
use auth_middleware::require_telegram_session;
use configured_agent_resolver::ConfiguredAgentResolver;
use console::{
    agents_page, agents_script, books_libraries_page, books_page, books_script,
    console_auth_script, console_root, console_script, console_stylesheet, conversations_page,
    desktop_header_script, desktop_monthly_planner_script, desktop_monthly_school_menus_script,
    families_page, favicon, gmail_automations_page, gmail_automations_script, integrations_page,
    invitation_page, libraries_script, list_configured_providers, list_registered_tools,
    login_page, login_script, meals_family_script, meals_page, mobile_admin_agents_page,
    mobile_admin_providers_page, mobile_admin_stylesheet, mobile_admin_tools_page,
    mobile_admin_usage_page, mobile_base_stylesheet, mobile_books_libraries_page,
    mobile_books_page, mobile_conversations_page, mobile_families_page,
    mobile_gmail_automations_page, mobile_integrations_page, mobile_meal_planner_page,
    mobile_meals_page, mobile_notes_page, mobile_profile_page, mobile_root,
    mobile_school_menus_page, mobile_script, mobile_shopping_list_page, mobile_stylesheet,
    mobile_tasks_page, notes_page, profile_page, providers_page, providers_script,
    providers_stylesheet, recipes_page, recipes_script, school_menus_page, school_menus_script,
    shopping_list_page, shopping_list_script, tasks_page, test_configured_providers, tools_page,
    tools_script, update_model_catalog_override, usage_page, usage_script, usage_stylesheet,
    weekly_planner_page, weekly_planner_script,
};
use media_integration::MediaIntegration;

const RUN_DRAIN_TIMEOUT: Duration = Duration::from_secs(30);

#[cfg(unix)]
async fn shutdown_signal() -> Result<()> {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("installing SIGTERM handler")?;

    tokio::select! {
        result = tokio::signal::ctrl_c() => {
            result.context("waiting for Ctrl+C")
        }
        _ = terminate.recv() => Ok(()),
    }
}

#[cfg(not(unix))]
async fn shutdown_signal() -> Result<()> {
    tokio::signal::ctrl_c().await.context("waiting for Ctrl+C")
}

async fn stop_telegram_tasks(tasks: &mut tokio::task::JoinSet<()>) {
    tasks.abort_all();
    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result
            && !error.is_cancelled()
        {
            warn!(%error, "Telegram background task stopped unexpectedly");
        }
    }
}

async fn wait_for_active_runs(manager: &RunManager) {
    let deadline = tokio::time::Instant::now() + RUN_DRAIN_TIMEOUT;

    loop {
        let active = manager
            .list()
            .await
            .into_iter()
            .filter(|run| !run.status.is_terminal())
            .count();

        if active == 0 {
            info!("all agent runs finished");
            return;
        }

        if tokio::time::Instant::now() >= deadline {
            warn!(
                active,
                "shutdown grace period elapsed; unfinished runs will be recovered on next startup when safe"
            );
            return;
        }

        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[actix_web::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    info!(data_dir = %args.data_dir.display(), host = %args.host, port = args.port,
        max_concurrent_runs = args.max_concurrent_runs, max_queued_runs = args.max_queued_runs,
        "starting agent platform");

    // Construct one gateway and share it with the bot adapter and all Telegram
    // tools. No other component is allowed to call getUpdates for this token.
    let telegram_gateway = match std::env::var("TELEGRAM_BOT_TOKEN") {
        Ok(token) => {
            let allowed = telegram::allowed_users_from_env()?;
            Some((TelegramGateway::new(&token), allowed))
        }
        Err(_) => None,
    };
    let gateway_for_tools = telegram_gateway
        .as_ref()
        .map(|(gateway, _)| gateway.clone());

    let cookie_secure = std::env::var("WEB_COOKIE_SECURE")
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let telegram_auth = Arc::new(TelegramAuth::new(
        std::env::var("TELEGRAM_BOT_USERNAME").ok(),
        cookie_secure,
    ));

    let task_registry =
        TaskRegistry::load(args.data_dir.join("tasks")).context("loading scheduled tasks")?;
    let reassigned_tasks = task_registry
        .reassign_agent("assistant", "secretario")
        .context("reassigning scheduled tasks from retired assistant agent")?;
    if reassigned_tasks > 0 {
        info!(
            count = reassigned_tasks,
            "scheduled tasks reassigned to Secretario"
        );
    }

    let meal_planner_config = match args.meal_planner_database {
        Some(path) => MealPlannerConfig::new(path)?,
        None => MealPlannerConfig::from_data_dir(&args.data_dir),
    };
    let meal_planner_store =
        MealPlannerStore::open(&meal_planner_config).context("opening Meal Planner storage")?;
    let meal_planner_schema_version = meal_planner_store.schema_version()?;
    info!(
        database = %meal_planner_config.database_path().display(),
        schema_version = meal_planner_schema_version,
        "Meal Planner storage initialized"
    );

    let family_store = Arc::new(
        SqliteFamilyStore::open(args.data_dir.join("families.sqlite"))
            .context("opening family and invitation storage")?,
    );
    let family_service = Arc::new(FamilyService::new(
        Arc::clone(&family_store) as Arc<dyn FamilyStore>,
        Arc::clone(&family_store) as Arc<dyn FamilyInvitationStore>,
    ));
    let google_oauth_state = agent_server::GoogleOAuthState::from_env(&args.data_dir)
        .map_err(anyhow::Error::msg)
        .context("configuring Google OAuth integration")?;
    let google_runtime = google_oauth_state.calendar_runtime(Arc::clone(&family_service));
    let media_integration = MediaIntegration::from_env(
        &args.data_dir,
        Arc::clone(&family_store) as Arc<dyn FamilyStore>,
    )
    .context("configuring media integrations")?;
    let media_api_state = media_integration.api.clone();

    let conversation_database = args
        .conversation_database
        .clone()
        .unwrap_or_else(|| args.data_dir.join("agent-storage.sqlite"));
    let model_catalog_override_store = Arc::new(
        SqliteModelCatalogOverrideStore::open(&conversation_database)
            .context("opening SQLite model catalogue override storage")?,
    );
    let model_catalog_overrides = model_catalog_override_store
        .load_overrides()
        .await
        .context("loading model catalogue overrides")?;
    let model_catalog_update_lock = Arc::new(tokio::sync::Mutex::new(()));

    let resolver = Arc::new(
        ConfiguredAgentResolver::load(
            &args.data_dir,
            gateway_for_tools,
            task_registry.clone(),
            meal_planner_store.clone(),
            Arc::clone(&family_store) as Arc<dyn FamilyStore>,
            google_runtime.clone(),
            media_integration.tools,
            model_catalog_overrides,
        )
        .with_context(|| {
            format!(
                "loading platform configuration from {}",
                args.data_dir.display()
            )
        })?,
    );
    info!(
        agents = resolver.agents.definitions().count(),
        "agent definitions loaded"
    );

    if telegram_gateway.is_some() && resolver.agents.get(&args.telegram_agent).is_none() {
        anyhow::bail!("Telegram agent '{}' is not configured", args.telegram_agent);
    }

    let agents = resolver.agent_catalog();
    let tools_catalog = resolver.tool_catalog();
    let providers_catalog = resolver.provider_catalog();
    let notes_store = resolver.notes.clone();
    let books_store = resolver.books.clone();
    let artifact_store = Arc::clone(&resolver.artifact_store);
    // Expiry is enforced on every read; this worker physically removes expired
    // rows so the durable store does not grow indefinitely.
    let artifact_pruner = if args.artifact_prune_interval_secs == 0 {
        info!("artifact expiry pruning disabled");
        None
    } else {
        let store = Arc::clone(&artifact_store);
        let interval = Duration::from_secs(args.artifact_prune_interval_secs);
        Some(tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            loop {
                ticker.tick().await;
                match store.prune_expired(chrono::Utc::now()).await {
                    Ok(0) => {}
                    Ok(deleted) => info!(deleted, "expired artifacts pruned"),
                    Err(error) => warn!(%error, "artifact expiry pruning failed; will retry"),
                }
            }
        }))
    };
    let telegram_agents = agents.list().to_vec();
    let executor = Arc::new(AgentRuntimeExecutor::new(resolver));
    let identity_store = Arc::new(
        FileUserIdentityStore::open(args.data_dir.join("users.json"))
            .context("opening persistent user identity storage")?,
    );
    let reassigned_profiles = identity_store
        .reassign_one_shot_agent("assistant", "secretario")
        .context("reassigning saved one-shot agent preferences")?;
    if reassigned_profiles > 0 {
        info!(
            count = reassigned_profiles,
            "one-shot agent preferences reassigned to Secretario"
        );
    }
    let conversation_store = Arc::new(
        SqliteConversationStore::open(&conversation_database)
            .context("opening SQLite conversation storage")?,
    );
    let import_report = conversation_store
        .import_legacy(args.data_dir.join("conversations"))
        .context("importing legacy conversations into SQLite")?;
    info!(
        database = %conversation_database.display(),
        imported = import_report.imported,
        already_present = import_report.already_present,
        active_mappings_imported = import_report.active_mappings_imported,
        "conversation storage initialized"
    );
    if !import_report.invalid_documents.is_empty()
        || !import_report.invalid_active_entries.is_empty()
    {
        anyhow::bail!(
            "legacy conversation import found {} invalid documents and {} invalid active mappings; fix the legacy data and restart (legacy files were preserved)",
            import_report.invalid_documents.len(),
            import_report.invalid_active_entries.len()
        );
    }
    let reassigned_conversations = conversation_store
        .reassign_agent("assistant", "secretario")
        .context("reassigning conversations from retired assistant agent")?;
    if reassigned_conversations > 0 {
        info!(
            count = reassigned_conversations,
            "conversations reassigned to Secretario"
        );
    }
    let execution_store = Arc::new(
        SqliteExecutionStore::open(&conversation_database)
            .context("opening SQLite execution history storage")?,
    );
    // Restore one-shot ownership before serving requests. Temporary
    // conversations are deleted after completion, so this association must
    // survive process restarts independently of the conversation store.
    for (run_id, owner) in execution_store
        .list_one_shot_run_owners()
        .await
        .context("loading one-shot run ownership")?
    {
        telegram_auth.register_run(run_id.clone(), &owner);
        telegram_auth.register_one_shot_run(run_id);
    }
    // Restore visibility for direct API runs whose ownership is persisted as
    // a stable EME user ID rather than a conversation or Telegram subject.
    for (run_id, owner) in execution_store
        .list_run_owners()
        .await
        .context("loading API run ownership")?
    {
        let user_id = UserId::from_str(&owner)
            .with_context(|| format!("invalid persisted owner for run {run_id}"))?;
        if let Some(identity) = identity_store
            .find_identity_for_user("telegram", user_id)
            .context("resolving API run owner identity")?
        {
            telegram_auth.register_run(
                run_id.to_string(),
                &format!("telegram:{}", identity.subject),
            );
        }
    }
    let manager = RunManager::new(executor, args.max_concurrent_runs, args.max_queued_runs)
        .context("configuring run manager")?
        .with_storage(execution_store.clone());
    recovery::recover_interrupted_runs(
        &manager,
        &execution_store,
        &conversation_store,
        &identity_store,
        &family_service,
        &task_registry,
    )
    .await
    .context("recovering interrupted agent runs")?;
    let task_scheduler = TaskScheduler::start(
        task_registry.clone(),
        manager.clone(),
        Arc::clone(&identity_store),
        Arc::clone(&family_service),
    );
    info!("task scheduler started");
    let gmail_automation_store =
        agent_server::GmailAutomationStore::open(args.data_dir.join("gmail_automations.sqlite"))
            .map_err(anyhow::Error::msg)
            .context("opening Gmail automation storage")?;
    let gmail_automation_worker = agent_server::start_gmail_automation_poller(
        gmail_automation_store.clone(),
        google_runtime.clone(),
        Arc::clone(&artifact_store),
        manager.clone(),
        Arc::clone(&identity_store),
        Arc::clone(&execution_store),
        Arc::clone(&telegram_auth),
    );
    let mut telegram_tasks = tokio::task::JoinSet::new();
    if let Some((gateway, allowed)) = telegram_gateway {
        // Subscribe before starting the poller so the first update cannot be lost.
        let updates = gateway.subscribe();
        telegram_tasks.spawn(gateway.clone().run());
        telegram_tasks.spawn(telegram::run_bot(
            gateway,
            allowed,
            args.telegram_agent.clone(),
            telegram_agents,
            manager.clone(),
            Arc::clone(&conversation_store),
            Arc::clone(&identity_store),
            Arc::clone(&family_store),
            Arc::clone(&family_service),
            Arc::clone(&telegram_auth),
            updates,
        ));
        info!(agent = %args.telegram_agent, "Telegram gateway enabled");
    } else {
        info!("Telegram gateway disabled (TELEGRAM_BOT_TOKEN is not set)");
    }

    let lan_invitation_config = LanInvitationConfig::from_env()
        .map_err(anyhow::Error::msg)
        .context("validating LAN_BASE_URL")?;
    if lan_invitation_config.is_some() {
        info!("LAN invitation links enabled");
    } else {
        error!(
            "LAN_BASE_URL is not set; LAN family invitation links are disabled. \
             Set LAN_BASE_URL to the server's private-network URL (for example \
             http://192.168.1.20:8080) and restart agent-server."
        );
    }

    let bind_address = (args.host, args.port);
    info!(address = %format!("http://{}:{}", bind_address.0, bind_address.1), "HTTP server listening");

    let manager_for_server = manager.clone();
    let server = HttpServer::new(move || {
        let mut app = App::new()
            .wrap(middleware::Logger::default())
            .wrap(middleware::from_fn(require_telegram_session))
            .app_data(web::Data::new(manager_for_server.clone()))
            .app_data(web::Data::new(agents.clone()))
            .app_data(web::Data::new(tools_catalog.clone()))
            .app_data(web::Data::new(providers_catalog.clone()))
            .app_data(web::Data::new(Arc::clone(&model_catalog_override_store)))
            .app_data(web::Data::new(Arc::clone(&model_catalog_update_lock)))
            .app_data(web::Data::new(Arc::clone(&conversation_store)))
            .app_data(web::Data::new(Arc::clone(&artifact_store)))
            .app_data(web::Data::new(Arc::clone(&execution_store)))
            .app_data(web::Data::new(Arc::clone(&identity_store)))
            .app_data(web::Data::new(Arc::clone(&family_service)))
            .app_data(web::Data::new(notes_store.clone()))
            .app_data(web::Data::new(books_store.clone()))
            .app_data(web::Data::new(task_registry.clone()))
            .app_data(web::Data::new(gmail_automation_store.clone()))
            .app_data(web::Data::new(meal_planner_store.clone()))
            .app_data(web::Data::new(google_oauth_state.clone()))
            .app_data(web::Data::new(media_api_state.clone()))
            .app_data(web::Data::from(Arc::clone(&telegram_auth)));
        if let Some(config) = lan_invitation_config.clone() {
            app = app.app_data(web::Data::new(config));
        }
        app.service(login_page)
            .service(login_script)
            .service(console_root)
            .service(mobile_root)
            .service(mobile_conversations_page)
            .service(mobile_admin_usage_page)
            .service(mobile_admin_providers_page)
            .service(mobile_admin_agents_page)
            .service(mobile_admin_tools_page)
            .service(mobile_admin_stylesheet)
            .service(mobile_families_page)
            .service(mobile_notes_page)
            .service(mobile_books_page)
            .service(mobile_books_libraries_page)
            .service(mobile_profile_page)
            .service(mobile_tasks_page)
            .service(mobile_meals_page)
            .service(mobile_meal_planner_page)
            .service(mobile_shopping_list_page)
            .service(mobile_school_menus_page)
            .service(mobile_base_stylesheet)
            .service(mobile_integrations_page)
            .service(mobile_gmail_automations_page)
            .service(conversations_page)
            .service(usage_page)
            .service(tools_page)
            .service(agents_page)
            .service(agents_script)
            .service(providers_page)
            .service(providers_script)
            .service(providers_stylesheet)
            .service(list_configured_providers)
            .service(update_model_catalog_override)
            .service(test_configured_providers)
            .service(tools_script)
            .service(list_registered_tools)
            .service(usage_script)
            .service(usage_stylesheet)
            .service(meals_page)
            .service(families_page)
            .service(notes_page)
            .service(books_page)
            .service(books_libraries_page)
            .service(books_script)
            .service(libraries_script)
            .service(profile_page)
            .service(integrations_page)
            .service(gmail_automations_page)
            .service(gmail_automations_script)
            .service(tasks_page)
            .service(recipes_page)
            .service(recipes_script)
            .service(school_menus_page)
            .service(meals_family_script)
            .service(school_menus_script)
            .service(weekly_planner_page)
            .service(weekly_planner_script)
            .service(desktop_monthly_planner_script)
            .service(desktop_monthly_school_menus_script)
            .service(shopping_list_page)
            .service(shopping_list_script)
            .service(console_stylesheet)
            .service(desktop_header_script)
            .service(console_auth_script)
            .service(console_script)
            .service(mobile_stylesheet)
            .service(mobile_script)
            .service(favicon)
            .service(invitation_page)
            .service(agent_server::auth::auth_api())
            .service(agent_server::google_integrations_api())
            .service(agent_server::gmail_automations_api())
            .service(agent_server::media_api())
            .service(agent_server::conversations_api())
            .service(agent_server::conversation_artifacts_v2_api())
            .service(agent_server::families_api())
            .service(agent_server::notes_api())
            .service(agent_server::books_api())
            .service(agent_server::libraries_api())
            // Register the more specific scope before /meal-planner; otherwise
            // the broader scope captures school-menu requests and returns 404.
            .service(agent_server::school_menus_api())
            .service(agent_server::meal_planner_api())
            .service(agent_server::profile_api())
            .service(agent_server::tasks_api())
            .service(agent_server::invitations_api())
            .service(agent_server::agents_api())
            .service(agent_server::runs_api())
    })
    .bind(bind_address)
    .with_context(|| format!("binding HTTP server to {}:{}", args.host, args.port))?
    .run();

    let server_handle = server.handle();
    tokio::pin!(server);
    let server_result = tokio::select! {
        result = &mut server => {
            task_scheduler.shutdown().await;
            result
        }
        signal = shutdown_signal() => {
            if let Err(error) = signal {
                warn!(%error, "failed while waiting for shutdown signal; stopping server anyway");
            }
            info!("shutdown signal received; stopping scheduled work and draining HTTP requests");
            task_scheduler.shutdown().await;
            stop_telegram_tasks(&mut telegram_tasks).await;
            server_handle.stop(true).await;
            server.await
        }
    };

    gmail_automation_worker.abort();
    let _ = gmail_automation_worker.await;

    // Stop inbound Telegram processing after the HTTP listener has stopped.
    // Runs already submitted by the adapter remain tracked by RunManager.
    stop_telegram_tasks(&mut telegram_tasks).await;
    wait_for_active_runs(&manager).await;

    if let Some(pruner) = artifact_pruner {
        pruner.abort();
        let _ = pruner.await;
    }
    if let Err(error) = &server_result {
        warn!(%error, "HTTP server stopped with an error");
    }
    server_result.context("running HTTP server")
}
