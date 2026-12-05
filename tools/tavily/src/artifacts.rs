//! Artifact creation for structured Tavily search results.

use agent_artifacts::{ArtifactProvenance, ArtifactScope, ArtifactValidation, NewArtifact};
use agent_runtime::{ToolContext, ToolError};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};

use crate::client::SearchResponse;

/// Store a search response as a reusable artifact when scoped access is available.
///
/// Unauthenticated/local executions retain the legacy inline response. Authenticated
/// executions return a compact descriptor; the payload can be retrieved later with
/// `artifact.inspect` or another trusted tool.
pub(crate) async fn create_search_artifact(
    context: &ToolContext,
    response: &SearchResponse,
) -> Result<Option<Value>, ToolError> {
    let Some(access) = context.artifacts.as_ref() else {
        return Ok(None);
    };

    let (scope, expires_at) = artifact_scope(context)?;
    let query = response.query.clone();
    let result_count = response.results.len();
    let mut value =
        serde_json::to_value(response).map_err(|error| ToolError::Execution(error.to_string()))?;
    let payload = value.as_object_mut().ok_or_else(|| {
        ToolError::Execution("Tavily search response must serialize as an object".into())
    })?;
    payload.insert(
        "_presentation".into(),
        json!({
            "title": "Web search results",
            "fields": [
                {"label": "Query", "path": "query"},
                {"label": "Results", "path": "result_count"}
            ]
        }),
    );
    payload.insert("result_count".into(), json!(result_count));

    let descriptor = access
        .create(NewArtifact {
            type_id: "web.search_results".into(),
            schema_version: 1,
            description: format!("Web search results for: {query}"),
            scope,
            provenance: ArtifactProvenance {
                source: "web.search".into(),
                run_id: context.run_id,
                parents: Vec::new(),
            },
            // The provider response is structurally parsed by the typed client.
            // Its page content remains untrusted data, never trusted instructions.
            validation: ArtifactValidation::Validated,
            expires_at,
            value,
        })
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;

    Ok(Some(json!({
        "artifact": descriptor,
        "query": query,
        "result_count": result_count
    })))
}

fn artifact_scope(
    context: &ToolContext,
) -> Result<(ArtifactScope, Option<DateTime<Utc>>), ToolError> {
    if let Some(conversation_id) = &context.conversation_id {
        if conversation_id.trim().is_empty() {
            return Err(ToolError::Configuration(
                "web search requires a non-empty conversation scope".into(),
            ));
        }
        return Ok((
            ArtifactScope::Conversation {
                conversation_id: conversation_id.clone(),
            },
            None,
        ));
    }

    let run_id = context.run_id.ok_or_else(|| {
        ToolError::Configuration(
            "web search artifact creation requires a trusted conversation or run scope".into(),
        )
    })?;
    Ok((
        ArtifactScope::Run { run_id },
        Some(Utc::now() + Duration::hours(24)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn conversation_search_artifacts_have_conversation_lifetime() {
        let context = ToolContext {
            conversation_id: Some("conversation-1".into()),
            run_id: Some(Uuid::from_u128(1)),
            ..ToolContext::default()
        };

        let (scope, expires_at) = artifact_scope(&context).unwrap();

        assert_eq!(
            scope,
            ArtifactScope::Conversation {
                conversation_id: "conversation-1".into()
            }
        );
        assert!(expires_at.is_none());
    }

    #[test]
    fn one_shot_search_artifacts_expire_after_twenty_four_hours() {
        let context = ToolContext {
            run_id: Some(Uuid::from_u128(1)),
            ..ToolContext::default()
        };

        let (scope, expires_at) = artifact_scope(&context).unwrap();

        assert_eq!(
            scope,
            ArtifactScope::Run {
                run_id: Uuid::from_u128(1)
            }
        );
        let expires_at = expires_at.unwrap();
        let remaining = expires_at - Utc::now();
        assert!(remaining > Duration::hours(23));
        assert!(remaining <= Duration::hours(24));
    }

    #[test]
    fn rejects_artifact_creation_without_a_trusted_scope() {
        let error = artifact_scope(&ToolContext::default()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("trusted conversation or run scope")
        );
    }

    #[test]
    fn rejects_empty_conversation_identifiers() {
        let context = ToolContext {
            conversation_id: Some("  ".into()),
            run_id: Some(Uuid::from_u128(1)),
            ..ToolContext::default()
        };
        assert!(artifact_scope(&context).is_err());
    }
}
