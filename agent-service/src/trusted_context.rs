//! Shared reconstruction of trusted execution context from current identity and
//! authorization stores. Callers resolve the durable owner; this module owns the
//! common profile, linked-identity and family-context logic.

use std::str::FromStr;

use agent_runtime::{FamilyContext, ToolContext};
use agent_storage::{FamilyId, FileUserIdentityStore, UserId, UserIdentityStore};

use crate::FamilyService;

/// Resolves a durable owner reference. Stable EME user IDs are preferred; legacy
/// `telegram:<subject>` references remain supported for old scheduled tasks and
/// conversation owners.
pub fn resolve_user_owner(
    owner: &str,
    identities: &FileUserIdentityStore,
) -> Result<Option<(UserId, Option<String>)>, String> {
    if let Ok(user_id) = UserId::from_str(owner) {
        let telegram_id = identities
            .find_identity_for_user("telegram", user_id)
            .map_err(|error| format!("resolving owner's Telegram identity: {error}"))?
            .map(|identity| identity.subject);
        return Ok(Some((user_id, telegram_id)));
    }

    let Some(subject) = owner
        .strip_prefix("telegram:")
        .filter(|subject| !subject.is_empty())
    else {
        return Ok(None);
    };
    let Some(identity) = identities
        .find_identity("telegram", subject)
        .map_err(|error| format!("resolving legacy Telegram owner: {error}"))?
    else {
        return Ok(None);
    };
    Ok(Some((identity.user_id, Some(identity.subject))))
}

/// Rebuilds the common trusted context using live profile and family data.
/// A selected family is always re-authorized. Callers may additionally request
/// all current memberships (conversation runs) or only the selected family
/// (scheduled tasks, matching their normal execution context).
pub async fn rebuild_tool_context(
    identities: &FileUserIdentityStore,
    families: &FamilyService,
    user_id: UserId,
    telegram_id: Option<String>,
    selected_family_id: Option<FamilyId>,
    conversation_id: Option<String>,
    include_all_families: bool,
) -> Result<Option<ToolContext>, String> {
    let Some(user) = identities
        .get_user(user_id)
        .map_err(|error| format!("loading user profile: {error}"))?
    else {
        return Ok(None);
    };

    let family = match selected_family_id {
        Some(family_id) => {
            let mut context = families
                .context_for_member(user_id, family_id)
                .await
                .map_err(|error| format!("selected family is no longer authorized: {error}"))?;
            enrich_family_context(&mut context, identities)?;
            Some(context)
        }
        None => None,
    };

    let family_contexts = if include_all_families {
        let mut contexts = families
            .contexts_for_member(user_id)
            .await
            .map_err(|error| error.to_string())?;
        for context in &mut contexts {
            enrich_family_context(context, identities)?;
        }
        contexts
    } else {
        family.iter().cloned().collect()
    };

    Ok(Some(ToolContext {
        user_id: Some(user_id.to_string()),
        timezone: user.timezone,
        telegram_id,
        family,
        families: family_contexts,
        conversation_id,
        ..ToolContext::default()
    }))
}

fn enrich_family_context(
    context: &mut FamilyContext,
    identities: &FileUserIdentityStore,
) -> Result<(), String> {
    for member in &mut context.members {
        let member_id = UserId::from_str(&member.user_id)
            .map_err(|error| format!("invalid family member identifier: {error}"))?;
        member.telegram_id = identities
            .find_identity_for_user("telegram", member_id)
            .map_err(|error| format!("resolving family member Telegram identity: {error}"))?
            .map(|identity| identity.subject);
        if let Some(user) = identities
            .get_user(member_id)
            .map_err(|error| format!("loading family member profile: {error}"))?
        {
            member.name = user.display_name;
            member.birthday = user.birthday;
        }
    }
    Ok(())
}
