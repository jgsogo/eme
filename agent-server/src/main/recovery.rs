//! Reconstructs trusted host context and resumes safe interrupted runs at startup.

use std::str::FromStr;

use agent_runtime::{FamilyContext, ToolContext};
use agent_service::{FamilyService, RunId, RunManager};
use agent_storage::{
    ConversationId, FileUserIdentityStore, RunStore, SqliteConversationStore, SqliteExecutionStore,
    StoredRun, StoredRunStatus, UserId, UserIdentityStore,
};
use tracing::{info, warn};

/// Requeues durable runs that can be safely resumed with freshly reconstructed
/// identity and authorization context.
///
/// Runs without a durable conversation are intentionally left for manual
/// intervention: their original trusted context is not persisted, so restoring
/// it from run/checkpoint data would be unsafe.
pub(super) async fn recover_interrupted_runs(
    manager: &RunManager,
    execution_store: &SqliteExecutionStore,
    conversations: &SqliteConversationStore,
    identities: &FileUserIdentityStore,
    families: &FamilyService,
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

    let mut resumed = 0usize;
    let mut skipped = 0usize;
    for run in candidates {
        let run_id = RunId::from_uuid(run.id);
        let context = match rebuild_context(&run, conversations, identities, families).await {
            Ok(Some(context)) => context,
            Ok(None) => {
                skipped += 1;
                warn!(%run_id, "skipping interrupted run because trusted context cannot be reconstructed");
                continue;
            }
            Err(error) => {
                skipped += 1;
                warn!(%run_id, %error, "skipping interrupted run because trusted context reconstruction failed");
                continue;
            }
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
    let conversation = match conversations.get(conversation_id) {
        Ok(conversation) => conversation,
        // A removed conversation no longer grants the authority it once did.
        Err(error) => return Err(format!("could not load owning conversation: {error}")),
    };

    let Some(subject) = conversation
        .owner
        .strip_prefix("telegram:")
        .filter(|subject| !subject.is_empty())
    else {
        return Ok(None);
    };
    let identity = match identities
        .find_identity("telegram", subject)
        .map_err(|error| error.to_string())?
    {
        Some(identity) => identity,
        None => return Ok(None),
    };
    let user = match identities
        .get_user(identity.user_id)
        .map_err(|error| error.to_string())?
    {
        Some(user) => user,
        None => return Ok(None),
    };

    let family = match conversation.selected_family_id {
        Some(family_id) => {
            let mut context = match families
                .context_for_member(identity.user_id, family_id)
                .await
            {
                Ok(context) => context,
                // Membership may have changed since the interrupted run began.
                Err(error) => {
                    return Err(format!("selected family is no longer authorized: {error}"));
                }
            };
            enrich_family_context(&mut context, identities)?;
            Some(context)
        }
        None => None,
    };

    // Re-resolve every current family membership rather than restoring the
    // roster captured by the interrupted process.
    let mut family_contexts = families
        .contexts_for_member(identity.user_id)
        .await
        .map_err(|error| error.to_string())?;
    for context in &mut family_contexts {
        enrich_family_context(context, identities)?;
    }

    Ok(Some(ToolContext {
        user_id: Some(identity.user_id.to_string()),
        timezone: user.timezone,
        telegram_id: Some(identity.subject),
        family,
        families: family_contexts,
        conversation_id: Some(conversation_id.to_string()),
        ..ToolContext::default()
    }))
}

fn enrich_family_context(
    context: &mut FamilyContext,
    identities: &FileUserIdentityStore,
) -> Result<(), String> {
    for member in &mut context.members {
        let member_id = UserId::from_str(&member.user_id).map_err(|error| error.to_string())?;
        member.telegram_id = identities
            .find_identity_for_user("telegram", member_id)
            .map_err(|error| error.to_string())?
            .map(|identity| identity.subject);
        if let Some(user) = identities
            .get_user(member_id)
            .map_err(|error| error.to_string())?
        {
            member.name = user.display_name;
            member.birthday = user.birthday;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime::{CancellationToken, Message, ToolContext};
    use agent_service::{ExecutionOutcome, ExecutionReport, RunExecutor, RunStatus};
    use agent_storage::{
        ConversationMessageStore, FamilyInvitationStore, FamilyStore,
        InMemoryFamilyInvitationStore, InMemoryFamilyStore, SqliteConversationStore, StoredMessage,
        StoredRun,
    };
    use async_trait::async_trait;
    use std::{sync::Arc, time::Duration};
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
}
