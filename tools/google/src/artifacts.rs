//! Shared artifact creation and resolution for Google Calendar tools.

use agent_artifacts::{
    ArtifactProvenance, ArtifactRef, ArtifactScope, ArtifactValidation, NewArtifact,
    validate_temporal_reference,
};
use agent_runtime::{ToolContext, ToolError};
use chrono::Utc;
use serde_json::{Value, json};

pub(crate) fn ensure_artifact_context(context: &ToolContext) -> Result<(), ToolError> {
    if context.artifacts.is_none() {
        return Err(ToolError::Configuration(
            "Google Calendar tools require authenticated scoped artifact access".into(),
        ));
    }
    if context.conversation_id.is_none() && context.run_id.is_none() {
        return Err(ToolError::Configuration(
            "Google Calendar tools require a trusted conversation or run scope".into(),
        ));
    }
    Ok(())
}

pub(crate) fn public_calendar_event(event: &Value) -> Value {
    let mut output = serde_json::Map::new();
    for field in [
        "id",
        "summary",
        "description",
        "location",
        "start",
        "end",
        "status",
        "updated",
        "htmlLink",
    ] {
        if let Some(value) = event.get(field) {
            output.insert(field.into(), value.clone());
        }
    }
    Value::Object(output)
}

pub(crate) async fn create_artifact(
    context: &ToolContext,
    type_id: &str,
    description: String,
    source: String,
    parents: Vec<ArtifactRef>,
    value: Value,
) -> Result<Value, ToolError> {
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Configuration(
            "Google Calendar tools require authenticated scoped artifact access".into(),
        )
    })?;
    let (scope, expires_at) = if let Some(conversation_id) = &context.conversation_id {
        (
            ArtifactScope::Conversation {
                conversation_id: conversation_id.clone(),
            },
            None,
        )
    } else {
        let run_id = context.run_id.ok_or_else(|| {
            ToolError::Configuration(
                "Google Calendar tools require a trusted conversation or run scope".into(),
            )
        })?;
        (
            ArtifactScope::Run { run_id },
            Some(Utc::now() + chrono::Duration::hours(24)),
        )
    };
    let descriptor = access
        .create(NewArtifact {
            type_id: type_id.into(),
            schema_version: 1,
            description,
            scope,
            provenance: ArtifactProvenance {
                source,
                run_id: context.run_id,
                parents,
            },
            validation: ArtifactValidation::Validated,
            expires_at,
            value,
        })
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
    serde_json::to_value(descriptor).map_err(|error| ToolError::Execution(error.to_string()))
}

pub(crate) async fn resolve_datetime_artifact(
    context: &ToolContext,
    arguments: &Value,
    name: &str,
    tool: &str,
) -> Result<(String, ArtifactRef), ToolError> {
    let reference: ArtifactRef = serde_json::from_value(
        arguments
            .get(name)
            .cloned()
            .ok_or_else(|| invalid(tool, &format!("'{name}' is required")))?,
    )
    .map_err(|error| {
        invalid(
            tool,
            &format!("'{name}' is not a valid artifact reference: {error}"),
        )
    })?;
    if reference.type_id != "temporal.resolved_datetime" || reference.schema_version != 1 {
        return Err(invalid(
            tool,
            &format!("'{name}' must reference temporal.resolved_datetime"),
        ));
    }
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Configuration(
            "artifact access is unavailable for this unauthenticated tool call".into(),
        )
    })?;
    let artifact = access
        .get(&reference)
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
    if artifact.metadata.validation != ArtifactValidation::Validated {
        return Err(invalid(
            tool,
            &format!("'{name}' artifact is not validated"),
        ));
    }
    validate_temporal_reference(
        "temporal.resolved_datetime",
        reference.schema_version,
        &artifact.value,
    )
    .map_err(|error| {
        invalid(
            tool,
            &format!("'{name}' temporal payload is invalid: {error}"),
        )
    })?;
    let datetime = artifact
        .value
        .get("datetime")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Execution(format!("'{name}' artifact has no datetime value")))?
        .to_owned();
    chrono::DateTime::parse_from_rfc3339(&datetime).map_err(|_| {
        invalid(
            tool,
            &format!("'{name}' artifact contains an invalid RFC 3339 datetime"),
        )
    })?;
    Ok((datetime, reference))
}

pub(crate) async fn resolve_calendar_event_artifact(
    context: &ToolContext,
    arguments: &Value,
    name: &str,
    tool: &str,
) -> Result<(String, String, ArtifactRef), ToolError> {
    let reference: ArtifactRef = serde_json::from_value(
        arguments
            .get(name)
            .cloned()
            .ok_or_else(|| invalid(tool, &format!("'{name}' is required")))?,
    )
    .map_err(|error| {
        invalid(
            tool,
            &format!("'{name}' is not a valid artifact reference: {error}"),
        )
    })?;
    if reference.type_id != "google.calendar_event" || reference.schema_version != 1 {
        return Err(invalid(
            tool,
            &format!("'{name}' must reference google.calendar_event"),
        ));
    }
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Configuration(
            "artifact access is unavailable for this unauthenticated tool call".into(),
        )
    })?;
    let artifact = access
        .get(&reference)
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
    if artifact.metadata.validation != ArtifactValidation::Validated {
        return Err(invalid(
            tool,
            &format!("'{name}' artifact is not validated"),
        ));
    }
    if artifact
        .value
        .get("calendar_id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
        || artifact
            .value
            .pointer("/event/id")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        return Err(invalid(
            tool,
            &format!("'{name}' calendar event payload is incomplete"),
        ));
    }
    let calendar_id = artifact
        .value
        .get("calendar_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Execution("calendar event artifact has no calendar_id".into()))?
        .to_owned();
    let event_id = artifact
        .value
        .pointer("/event/id")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Execution("calendar event artifact has no event ID".into()))?
        .to_owned();
    Ok((calendar_id, event_id, reference))
}

pub(crate) fn artifact_response(artifact: Value) -> Result<String, ToolError> {
    serde_json::to_string_pretty(&json!({ "artifact": artifact }))
        .map_err(|error| ToolError::Execution(error.to_string()))
}

fn invalid(tool: &str, message: &str) -> ToolError {
    ToolError::InvalidArguments {
        tool_name: tool.into(),
        errors: vec![message.into()],
    }
}
