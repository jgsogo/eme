//! Reconstructs trusted host context and resumes safe interrupted runs at startup.

use std::{collections::HashMap, str::FromStr};

use agent_runtime::ToolContext;
use agent_service::{rebuild_tool_context, resolve_user_owner, FamilyService, RunId, RunManager};
use agent_storage::{
    ConversationId, FileUserIdentityStore, RunStore, SqliteConversationStore, SqliteExecutionStore,
    StoredRun, StoredRunStatus, UserId, UserIdentityStore,
};
use tasks_tool::TaskRegistry;
use tracing::{info, warn};

/// Requeues durable runs that can be safely resumed with freshly reconstructed
/// identity and authorization context.
///
/// Conversation runs are resolved from their current owner and selected family.
/// Conversation-less scheduled runs are resolved from their durable task association
/// and the current task owner/family configuration. No checkpoint-supplied context
/// is trusted.
pub(super) async fn recover_interrupted_runs(
    manager: &RunManager,
    execution_store: &SqliteExecutionStore,
    conversations: &SqliteConversationStore,
    identities: &FileUserIdentityStore,
    families: &FamilyService,
    tasks: &TaskRegistry,
) -> anyhow::Result<()> {
    let mut candidates = execution_store
        .list_runs(None)
        .await
        .map_err(anyhow::Error::msg)?;
    candidates.retain(|run| {
        matches!(
            run.status,
            StoredRunStatus::Queued | StoredRunStatus::Running
        )
    });
    // Preserve the original admission order when the bounded queue is rebuilt.
    candidates.sort_by(|left, right| left.created_at.cmp(&right.created_at));
    let run_owners = execution_store
        .list_run_owners()
        .await
        .map_err(anyhow::Error::msg)?
        .into_iter()
        .collect::<HashMap<_, _>>();

    let mut resumed = 0usize;
    let mut skipped = 0usize;
    for run in candidates {
        let run_id = RunId::from_uuid(run.id);
        let context = match rebuild_context(&run, conversations, identities, families).await {
            Ok(Some(context)) => Some(context),
            Ok(None) => match rebuild_task_context(
                run_id,
                manager,
                tasks,
                identities,
                families,
            )
            .await
            {
                Ok(Some(context)) => Some(context),
                Ok(None) => match rebuild_api_run_context(run.id, &run_owners, identities, families).await {
                    Ok(context) => context,
                    Err(error) => {
                        skipped += 1;
                        warn!(%run_id, %error, "skipping interrupted API run because trusted context reconstruction failed");
                        continue;
                    }
                },
                Err(error) => {
                    skipped += 1;
                    warn!(%run_id, %error, "skipping interrupted task run because trusted context reconstruction failed");
                    continue;
                }
            },
            Err(error) => {
                skipped += 1;
                warn!(%run_id, %error, "skipping interrupted run because trusted context reconstruction failed");
                continue;
            }
        };
        let Some(context) = context else {
            skipped += 1;
            warn!(%run_id, "skipping interrupted run because no supported durable owner could be resolved");
            continue;
        };

        match manager.resume(run_id, context).await {
            Ok(()) => resumed += 1,
            Err(error) if error == "run queue is full" => {
                warn!(%run_id, "startup recovery reached the run queue capacity; remaining runs will require a later recovery attempt");
                break;
            }
            Err(error) => {
                skipped += 1;
                warn!(%run_id, %error, "interrupted run is not safe to resume");
            }
        }
    }

    info!(resumed, skipped, "startup run recovery finished");
    Ok(())
}

async fn rebuild_context(
    run: &StoredRun,
    conversations: &SqliteConversationStore,
    identities: &FileUserIdentityStore,
    families: &FamilyService,
) -> Result<Option<ToolContext>, String> {
    let Some(conversation_id) = run.conversation_id else {
        return Ok(None);
    };
    let conversation_id = ConversationId::from_str(&conversation_id.to_string())
        .map_err(|error| error.to_string())?;
    let conversation = conversations
        .get(conversation_id)
        .map_err(|error| format!("could not load owning conversation: {error}"))?;

    let Some((user_id, telegram_id)) =
        resolve_user_owner(&conversation.owner, identities)?
    else {
        return Ok(None);
    };

    rebuild_tool_context(
        identities,
        families,
        user_id,
        telegram_id,
        conversation.selected_family_id,
        Some(conversation_id.to_string()),
        true,
    )
    .await
}

/// Rebuilds the minimal context used by direct /runs submissions from their
/// separately persisted authenticated EME user ID.
async fn rebuild_api_run_context(
    run_id: uuid::Uuid,
    owners: &HashMap<uuid::Uuid, String>,
    identities: &FileUserIdentityStore,
    families: &FamilyService,
) -> Result<Option<ToolContext>, String> {
    let Some(owner) = owners.get(&run_id) else {
        return Ok(None);
    };
    let user_id = UserId::from_str(owner)
        .map_err(|error| format!("invalid persisted run owner: {error}"))?;
    let telegram_id = identities
        .find_identity_for_user("telegram", user_id)
        .map_err(|error| format!("resolving API run owner's Telegram identity: {error}"))?
        .map(|identity| identity.subject);
    rebuild_tool_context(
        identities,
        families,
        user_id,
        telegram_id,
        None,
        None,
        false,
    )
    .await
}

/// Resolves a scheduled run through its durable task/run association, then
/// delegates profile and authorization reconstruction to the shared resolver.
async fn rebuild_task_context(
    run_id: RunId,
    manager: &RunManager,
    tasks: &TaskRegistry,
    identities: &FileUserIdentityStore,
    families: &FamilyService,
) -> Result<Option<ToolContext>, String> {
    let mut matched_task = None;
    for task in tasks.snapshot() {
        let task_runs = manager
            .task_runs(task.id)
            .await
            .map_err(|error| format!("loading task/run associations: {error}"))?;
        if task_runs.iter().any(|run| run.id == run_id) {
            if matched_task.is_some() {
                return Err("run is associated with more than one scheduled task".into());
            }
            matched_task = Some(task);
        }
    }
    let Some(task) = matched_task else {
        return Ok(None);
    };
    let Some((user_id, telegram_id)) = resolve_user_owner(&task.user_id, identities)? else {
        return Ok(None);
    };

    rebuild_tool_context(
        identities,
        families,
        user_id,
        telegram_id,
        task.family_id,
        None,
        false,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime::{CancellationToken, Message, ToolContext};
    use agent_service::{ExecutionOutcome, ExecutionReport, RunExecutor, RunStatus};
    use agent_storage::{
        ConversationMessageStore, FamilyInvitationStore, FamilyStore,
        InMemoryFamilyInvitationStore, InMemoryFamilyStore, SqliteConversationStore, StoredMessage,
        StoredRun, UserIdentityStore,
    };
    use async_trait::async_trait;
    use std::{sync::Arc, time::Duration};
    use tasks_tool::{NewTask, TaskRegistry};
    use uuid::Uuid;

    struct CompletingExecutor;

    #[async_trait]
    impl RunExecutor for CompletingExecutor {
        async fn execute(
            &self,
            _run_id: RunId,
            _agent: String,
            input: String,
            mut history: Vec<Message>,
            context: ToolContext,
            _cancellation: CancellationToken,
        ) -> Result<ExecutionReport, String> {
            assert!(context.user_id.is_some());
            assert_eq!(context.telegram_id.as_deref(), Some("12345"));
            history.push(Message::User { content: input });
            history.push(Message::Assistant {
                content: Some("recovered".into()),
                tool_calls: Vec::new(),
                model_id: Some("test/model".into()),
                generated_at: Some(chrono::Utc::now()),
            });
            Ok(ExecutionReport {
                outcome: ExecutionOutcome::Completed(Some("recovered".into())),
                runtime_events: Vec::new(),
                messages: Some(history),
                artifacts: Vec::new(),
            })
        }
    }

    #[tokio::test]
    async fn startup_recovery_requeues_a_queued_conversation_run_with_fresh_context() {
        let directory =
            std::env::temp_dir().join(format!("eme-startup-recovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let database = directory.join("platform.sqlite");
        let conversations = SqliteConversationStore::open(&database).unwrap();
        let conversation = conversations.create("telegram:12345", "assistant").unwrap();
        let identities = FileUserIdentityStore::open(directory.join("users.json")).unwrap();
        let (user, _) = identities
            .resolve_or_create("telegram", "12345", Some("Test user"))
            .unwrap();
        let execution_store = Arc::new(SqliteExecutionStore::open(&database).unwrap());
        let run_id = Uuid::new_v4();
        let now = chrono::Utc::now();

        execution_store
            .insert_run(StoredRun {
                id: run_id,
                conversation_id: Some(Uuid::parse_str(&conversation.id.to_string()).unwrap()),
                agent: "assistant".into(),
                input: "continue after restart".into(),
                status: StoredRunStatus::Queued,
                created_at: now,
                started_at: None,
                finished_at: None,
                response: None,
                error: None,
            })
            .await
            .unwrap();
        execution_store
            .append_message(StoredMessage {
                conversation_id: Uuid::parse_str(&conversation.id.to_string()).unwrap(),
                run_id: Some(run_id),
                sequence: 0,
                message: Message::User {
                    content: "continue after restart".into(),
                },
                created_at: now,
            })
            .await
            .unwrap();

        let family_store: Arc<dyn FamilyStore> = Arc::new(InMemoryFamilyStore::default());
        let invitation_store: Arc<dyn FamilyInvitationStore> = Arc::new(
            InMemoryFamilyInvitationStore::new(Arc::clone(&family_store)),
        );
        let families = FamilyService::new(family_store, invitation_store);
        let manager = RunManager::new(Arc::new(CompletingExecutor), 1, 4)
            .unwrap()
            .with_storage(execution_store.clone());

        assert_eq!(
            user.id.to_string(),
            identities
                .find_identity("telegram", "12345")
                .unwrap()
                .unwrap()
                .user_id
                .to_string()
        );

        recover_interrupted_runs(
            &manager,
            &execution_store,
            &conversations,
            &identities,
            &families,
            &TaskRegistry::load(directory.join("tasks")).unwrap(),
        )
        .await
        .unwrap();

        let id = RunId::from_uuid(run_id);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if manager
                    .get(id)
                    .await
                    .is_some_and(|run| run.status == RunStatus::Completed)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("queued run should complete after startup recovery");

        assert_eq!(
            manager.get(id).await.unwrap().response.as_deref(),
            Some("recovered")
        );

        drop(manager);
        drop(execution_store);
        drop(conversations);
        let _ = std::fs::remove_dir_all(directory);
    }

    struct NonTelegramCompletingExecutor;

    #[async_trait]
    impl RunExecutor for NonTelegramCompletingExecutor {
        async fn execute(
            &self,
            _run_id: RunId,
            _agent: String,
            _input: String,
            _history: Vec<Message>,
            context: ToolContext,
            _cancellation: CancellationToken,
        ) -> Result<ExecutionReport, String> {
            assert!(context.user_id.is_some());
            assert!(context.telegram_id.is_none());
            Ok(ExecutionReport {
                outcome: ExecutionOutcome::Completed(Some("task recovered".into())),
                runtime_events: Vec::new(),
                messages: None,
                artifacts: Vec::new(),
            })
        }
    }

    #[tokio::test]
    async fn startup_recovery_requeues_a_scheduled_run_owned_by_a_non_telegram_user() {
        let directory = std::env::temp_dir()
            .join(format!("eme-task-run-recovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let database = directory.join("platform.sqlite");
        let conversations = SqliteConversationStore::open(&database).unwrap();
        let identities = FileUserIdentityStore::open(directory.join("users.json")).unwrap();
        let user = identities.create_user("Task owner", None).unwrap();
        let tasks = TaskRegistry::load(directory.join("tasks")).unwrap();
        tasks.validate_agents(vec!["assistant".to_owned()]).unwrap();
        let task = tasks
            .add(
                &user.id.to_string(),
                NewTask {
                    name: "daily".into(),
                    description: "A non-Telegram scheduled task".into(),
                    agent: "assistant".into(),
                    prompt: "prepare the daily report".into(),
                    schedule: Some("0 0 0 * * *".into()),
                    at: None,
                    timezone: Some("UTC".into()),
                    family_id: None,
                },
            )
            .unwrap();

        let execution_store = Arc::new(SqliteExecutionStore::open(&database).unwrap());
        let run_id = Uuid::new_v4();
        let now = chrono::Utc::now();
        execution_store
            .insert_run(StoredRun {
                id: run_id,
                conversation_id: None,
                agent: "assistant".into(),
                input: "prepare the daily report".into(),
                status: StoredRunStatus::Queued,
                created_at: now,
                started_at: None,
                finished_at: None,
                response: None,
                error: None,
            })
            .await
            .unwrap();
        execution_store
            .associate_task_run(task.id, run_id)
            .await
            .unwrap();

        let family_store: Arc<dyn FamilyStore> = Arc::new(InMemoryFamilyStore::default());
        let invitation_store: Arc<dyn FamilyInvitationStore> = Arc::new(
            InMemoryFamilyInvitationStore::new(Arc::clone(&family_store)),
        );
        let families = FamilyService::new(family_store, invitation_store);
        let manager = RunManager::new(Arc::new(NonTelegramCompletingExecutor), 1, 4)
            .unwrap()
            .with_storage(execution_store.clone());

        recover_interrupted_runs(
            &manager,
            &execution_store,
            &conversations,
            &identities,
            &families,
            &tasks,
        )
        .await
        .unwrap();

        let id = RunId::from_uuid(run_id);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if manager
                    .get(id)
                    .await
                    .is_some_and(|run| run.status == RunStatus::Completed)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("scheduled run should complete after startup recovery");
        assert_eq!(
            manager.get(id).await.unwrap().response.as_deref(),
            Some("task recovered")
        );

        drop(manager);
        drop(execution_store);
        drop(conversations);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[tokio::test]
    async fn startup_recovery_requeues_a_direct_api_run_from_persisted_user_ownership() {
        let directory = std::env::temp_dir()
            .join(format!("eme-api-run-recovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let database = directory.join("platform.sqlite");
        let conversations = SqliteConversationStore::open(&database).unwrap();
        let identities = FileUserIdentityStore::open(directory.join("users.json")).unwrap();
        let user = identities.create_user("API owner", None).unwrap();
        let execution_store = Arc::new(SqliteExecutionStore::open(&database).unwrap());
        let run_id = Uuid::new_v4();
        let now = chrono::Utc::now();
        execution_store
            .insert_run(StoredRun {
                id: run_id,
                conversation_id: None,
                agent: "assistant".into(),
                input: "run after restart".into(),
                status: StoredRunStatus::Queued,
                created_at: now,
                started_at: None,
                finished_at: None,
                response: None,
                error: None,
            })
            .await
            .unwrap();
        execution_store
            .associate_run_owner(run_id, &user.id.to_string())
            .await
            .unwrap();

        let family_store: Arc<dyn FamilyStore> = Arc::new(InMemoryFamilyStore::default());
        let invitation_store: Arc<dyn FamilyInvitationStore> = Arc::new(
            InMemoryFamilyInvitationStore::new(Arc::clone(&family_store)),
        );
        let families = FamilyService::new(family_store, invitation_store);
        let tasks = TaskRegistry::load(directory.join("tasks")).unwrap();
        let manager = RunManager::new(Arc::new(NonTelegramCompletingExecutor), 1, 4)
            .unwrap()
            .with_storage(execution_store.clone());

        recover_interrupted_runs(
            &manager,
            &execution_store,
            &conversations,
            &identities,
            &families,
            &tasks,
        )
        .await
        .unwrap();

        let id = RunId::from_uuid(run_id);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if manager
                    .get(id)
                    .await
                    .is_some_and(|run| run.status == RunStatus::Completed)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("API run should complete after startup recovery");
        assert_eq!(
            manager.get(id).await.unwrap().response.as_deref(),
            Some("task recovered")
        );

        drop(manager);
        drop(execution_store);
        drop(conversations);
        let _ = std::fs::remove_dir_all(directory);
    }
}
