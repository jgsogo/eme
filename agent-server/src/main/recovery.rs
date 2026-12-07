//! Reconstructs trusted host context and resumes safe interrupted runs at startup.

use std::str::FromStr;

use agent_runtime::{FamilyContext, ToolContext};
use agent_service::{FamilyService, RunId, RunManager};
use agent_storage::{
    ConversationId, FileUserIdentityStore, RunStore, SqliteConversationStore,
    SqliteExecutionStore, StoredRun, StoredRunStatus, UserId, UserIdentityStore,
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
                Err(error) => return Err(format!("selected family is no longer authorized: {error}")),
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
        let member_id =
            UserId::from_str(&member.user_id).map_err(|error| error.to_string())?;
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
