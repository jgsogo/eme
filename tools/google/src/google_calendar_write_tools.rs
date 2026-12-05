//! Agent-facing Google Calendar event creation and update tools.
use crate::{
    GoogleCalendarRuntimeConfig,
    artifacts::{
        artifact_response, create_artifact, ensure_artifact_context,
        resolve_calendar_event_artifact, resolve_datetime_artifact,
    },
    calendar::GoogleCalendarClient,
};
use agent_artifacts::ArtifactRef;
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use chrono::DateTime;
use serde_json::{Map, Value, json};

pub(crate) struct GoogleCalendarCreateEvent {
    runtime: Option<GoogleCalendarRuntimeConfig>,
}
impl GoogleCalendarCreateEvent {
    pub(crate) fn new(runtime: Option<GoogleCalendarRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GoogleCalendarCreateEvent {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        ensure_artifact_context(context)?;
        let calendar_id =
            required_string(&arguments, "calendar_id", "google_calendar_create_event")?;
        let summary = required_string(&arguments, "summary", "google_calendar_create_event")?;
        let (start, start_ref) = resolve_datetime_artifact(
            context,
            &arguments,
            "start_artifact",
            "google_calendar_create_event",
        )
        .await?;
        let (end, end_ref) = resolve_datetime_artifact(
            context,
            &arguments,
            "end_artifact",
            "google_calendar_create_event",
        )
        .await?;
        if parse_datetime(&start, "start", "google_calendar_create_event")?
            >= parse_datetime(&end, "end", "google_calendar_create_event")?
        {
            return invalid(
                "google_calendar_create_event",
                "'start' must be earlier than 'end'",
            );
        }
        let mut event = Map::new();
        event.insert("summary".into(), Value::String(summary.to_owned()));
        event.insert("start".into(), json!({"dateTime": start}));
        event.insert("end".into(), json!({"dateTime": end}));
        add_optional_text(
            &mut event,
            &arguments,
            "description",
            8192,
            "google_calendar_create_event",
        )?;
        add_optional_text(
            &mut event,
            &arguments,
            "location",
            1024,
            "google_calendar_create_event",
        )?;

        let (client, authorized, public_id) =
            authorized_client(self.runtime.as_ref(), context, calendar_id).await?;
        let created = client
            .create_event(
                &authorized.calendar.provider_calendar_id,
                Value::Object(event),
            )
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        tracing::info!(
            audit_event = "google_calendar_event_write",
            operation = "create",
            user_id = context.user_id.as_deref().unwrap_or("unknown"),
            calendar_id = %public_id,
            event_id = created.get("id").and_then(|value| value.as_str()).unwrap_or("unknown"),
            "Google Calendar event write completed"
        );
        let event = public_event(created);
        let artifact = store_calendar_event_artifact(
            context,
            &public_id,
            &event,
            "create",
            vec![start_ref, end_ref],
        )
        .await?;
        artifact_response(artifact)
    }
}

pub(crate) struct GoogleCalendarUpdateEvent {
    runtime: Option<GoogleCalendarRuntimeConfig>,
}
impl GoogleCalendarUpdateEvent {
    pub(crate) fn new(runtime: Option<GoogleCalendarRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GoogleCalendarUpdateEvent {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        ensure_artifact_context(context)?;
        let calendar_id =
            required_string(&arguments, "calendar_id", "google_calendar_update_event")?;
        let (artifact_calendar_id, event_id, event_ref) = resolve_calendar_event_artifact(
            context,
            &arguments,
            "event_artifact",
            "google_calendar_update_event",
        )
        .await?;
        if artifact_calendar_id != calendar_id {
            return invalid(
                "google_calendar_update_event",
                "'event_artifact' belongs to a different calendar",
            );
        }
        let mut patch = Map::new();
        add_optional_text(
            &mut patch,
            &arguments,
            "summary",
            1024,
            "google_calendar_update_event",
        )?;
        add_optional_text(
            &mut patch,
            &arguments,
            "description",
            8192,
            "google_calendar_update_event",
        )?;
        add_optional_text(
            &mut patch,
            &arguments,
            "location",
            1024,
            "google_calendar_update_event",
        )?;
        let mut parents = vec![event_ref];
        let has_start_artifact = arguments.get("start_artifact").is_some();
        let has_end_artifact = arguments.get("end_artifact").is_some();
        match (has_start_artifact, has_end_artifact) {
            (true, true) => {
                let (start, start_ref) = resolve_datetime_artifact(
                    context,
                    &arguments,
                    "start_artifact",
                    "google_calendar_update_event",
                )
                .await?;
                let (end, end_ref) = resolve_datetime_artifact(
                    context,
                    &arguments,
                    "end_artifact",
                    "google_calendar_update_event",
                )
                .await?;
                parents.extend([start_ref, end_ref]);
                if parse_datetime(&start, "start", "google_calendar_update_event")?
                    >= parse_datetime(&end, "end", "google_calendar_update_event")?
                {
                    return invalid(
                        "google_calendar_update_event",
                        "'start' must be earlier than 'end'",
                    );
                }
                patch.insert("start".into(), json!({"dateTime": start}));
                patch.insert("end".into(), json!({"dateTime": end}));
            }
            (false, false) => {}
            _ => {
                return invalid(
                    "google_calendar_update_event",
                    "provide both start_artifact and end_artifact when changing event time",
                );
            }
        }
        if patch.is_empty() {
            return invalid(
                "google_calendar_update_event",
                "provide at least one event field to update",
            );
        }

        let (client, authorized, public_id) =
            authorized_client(self.runtime.as_ref(), context, calendar_id).await?;
        let updated = client
            .update_event(
                &authorized.calendar.provider_calendar_id,
                &event_id,
                Value::Object(patch),
            )
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        tracing::info!(
            audit_event = "google_calendar_event_write",
            operation = "update",
            user_id = context.user_id.as_deref().unwrap_or("unknown"),
            calendar_id = %public_id,
            event_id = updated.get("id").and_then(|value| value.as_str()).unwrap_or(event_id.as_str()),
            "Google Calendar event write completed"
        );
        let event = public_event(updated);
        let artifact =
            store_calendar_event_artifact(context, &public_id, &event, "update", parents).await?;
        artifact_response(artifact)
    }
}

async fn authorized_client(
    runtime: Option<&GoogleCalendarRuntimeConfig>,
    context: &ToolContext,
    calendar_id: &str,
) -> Result<
    (
        GoogleCalendarClient,
        agent_service::AuthorizedGoogleCalendar,
        String,
    ),
    ToolError,
> {
    let runtime = runtime.ok_or_else(|| {
        ToolError::Configuration("Google Calendar OAuth is not configured on this server.".into())
    })?;
    let user_id = context.user_id.as_deref().ok_or_else(|| {
        ToolError::Configuration("Google Calendar requires an authenticated EME user.".into())
    })?;
    let family_id = context
        .family
        .as_ref()
        .map(|family| family.family_id.as_str());
    // This rechecks owner/family permissions and Google write scope before token decryption.
    let authorized = runtime
        .access
        .authorize_write(user_id, calendar_id, family_id)
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
    let token = runtime
        .refresh_access_token(authorized.calendar.connection_id, &authorized.refresh_token)
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
    let client = GoogleCalendarClient::from_access_token(token);
    let public_id = authorized.calendar.id.to_string();
    Ok((client, authorized, public_id))
}

/// Stores the provider-confirmed event as the only successful tool result.
/// If persistence fails after the provider write, the error explicitly reports
/// that the external operation succeeded so callers must not retry it blindly.
async fn store_calendar_event_artifact(
    context: &ToolContext,
    calendar_id: &str,
    event: &Value,
    operation: &str,
    parents: Vec<ArtifactRef>,
) -> Result<Value, ToolError> {
    create_artifact(
        context,
        "google.calendar_event",
        format!("Google Calendar event {}", operation),
        format!("google.calendar.{operation}_event"),
        parents,
        json!({ "calendar_id": calendar_id, "event": event }),
    )
    .await
    .map_err(|error| {
        let event_id = event.get("id").and_then(Value::as_str).unwrap_or("unknown");
        ToolError::Execution(calendar_artifact_persistence_error(
            operation,
            calendar_id,
            event_id,
            &error.to_string(),
        ))
    })
}

fn calendar_artifact_persistence_error(
    operation: &str,
    calendar_id: &str,
    event_id: &str,
    error: &str,
) -> String {
    format!(
        "Google Calendar {operation} succeeded, but its artifact could not be persisted ({error}). The provider event already exists: calendar_id={calendar_id}, event_id={event_id}. Do not retry this write; reconcile or retrieve this provider event and recreate its artifact."
    )
}

fn required_string<'a>(args: &'a Value, name: &str, tool: &str) -> Result<&'a str, ToolError> {
    args.get(name)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ToolError::InvalidArguments {
            tool_name: tool.into(),
            errors: vec![format!("'{name}' must be a non-empty string.")],
        })
}
fn parse_datetime(
    value: &str,
    name: &str,
    tool: &str,
) -> Result<DateTime<chrono::FixedOffset>, ToolError> {
    DateTime::parse_from_rfc3339(value).map_err(|_| ToolError::InvalidArguments {
        tool_name: tool.into(),
        errors: vec![format!(
            "'{name}' must be an RFC 3339 timestamp with an explicit timezone."
        )],
    })
}
fn add_optional_text(
    target: &mut Map<String, Value>,
    args: &Value,
    name: &str,
    max_len: usize,
    tool: &str,
) -> Result<(), ToolError> {
    if let Some(value) = args.get(name) {
        let value = value.as_str().ok_or_else(|| ToolError::InvalidArguments {
            tool_name: tool.into(),
            errors: vec![format!("'{name}' must be a string.")],
        })?;
        if value.chars().count() > max_len {
            return invalid(tool, &format!("'{name}' exceeds {max_len} characters"));
        }
        target.insert(name.into(), Value::String(value.to_owned()));
    }
    Ok(())
}
fn invalid<T>(tool: &str, message: &str) -> Result<T, ToolError> {
    Err(ToolError::InvalidArguments {
        tool_name: tool.into(),
        errors: vec![message.into()],
    })
}
fn public_event(event: Value) -> Value {
    let mut output = Map::new();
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
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_timezone_free_datetimes() {
        assert!(parse_datetime("2026-11-18T10:00:00", "start", "tool").is_err());
        assert!(parse_datetime("2026-11-18T10:00:00+01:00", "start", "tool").is_ok());
    }
    #[test]
    fn artifact_persistence_failure_identifies_the_completed_provider_write() {
        let message = calendar_artifact_persistence_error(
            "create",
            "calendar-123",
            "event-456",
            "database unavailable",
        );
        assert!(message.contains("calendar_id=calendar-123"));
        assert!(message.contains("event_id=event-456"));
        assert!(message.contains("Do not retry this write"));
        assert!(message.contains("recreate its artifact"));
    }

    #[test]
    fn event_response_exposes_only_safe_fields() {
        let event = public_event(
            json!({"id":"event-1","summary":"Planning","organizer":{"email":"private@example.com"}}),
        );
        assert_eq!(event["id"], "event-1");
        assert!(event.get("organizer").is_none());
    }
}

#[cfg(test)]
mod artifact_tests {
    use super::*;
    use agent_artifacts::{
        ArtifactAccessContext, ArtifactProvenance, ArtifactScope, ArtifactStore,
        ArtifactValidation, InMemoryArtifactStore, NewArtifact,
    };
    use agent_runtime::{ToolDefinition, ToolDispatcher, ToolRegistry};
    use async_trait::async_trait;
    use std::sync::Arc;

    struct StoreCalendarEventArtifact;

    #[async_trait]
    impl Tool for StoreCalendarEventArtifact {
        async fn execute(
            &self,
            context: &ToolContext,
            _arguments: Value,
        ) -> Result<String, ToolError> {
            let artifact = store_calendar_event_artifact(
                context,
                "calendar-1",
                &json!({
                    "id": "event-1",
                    "summary": "Planning",
                    "start": {"dateTime": "2026-12-02T09:30:00+01:00"}
                }),
                "create",
                Vec::new(),
            )
            .await?;
            serde_json::to_string(&artifact)
                .map_err(|error| ToolError::Execution(error.to_string()))
        }
    }

    struct ResolveArtifact;

    #[async_trait]
    impl Tool for ResolveArtifact {
        async fn execute(
            &self,
            context: &ToolContext,
            arguments: Value,
        ) -> Result<String, ToolError> {
            crate::artifacts::resolve_datetime_artifact(
                context,
                &arguments,
                "start_artifact",
                "test",
            )
            .await
            .map(|(datetime, _)| datetime)
        }
    }

    #[tokio::test]
    async fn calendar_write_result_is_stored_as_a_scoped_artifact() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let mut registry = ToolRegistry::new(store.clone());
        registry
            .register(
                ToolDefinition {
                    name: "store_event".into(),
                    description: "Store a calendar event artifact".into(),
                    parameters: json!({"type":"object"}),
                },
                StoreCalendarEventArtifact,
            )
            .unwrap();
        let context = ToolContext {
            user_id: Some("user-1".into()),
            conversation_id: Some("conversation-1".into()),
            run_id: None,
            ..ToolContext::default()
        };

        let result = registry
            .execute(&context, "store_event", json!({}))
            .await
            .unwrap();
        let descriptor: Value = serde_json::from_str(&result).unwrap();
        let reference: ArtifactRef =
            serde_json::from_value(descriptor["reference"].clone()).unwrap();
        assert_eq!(reference.type_id, "google.calendar_event");

        let artifact = store
            .get(
                &ArtifactAccessContext {
                    principal_id: "user-1".into(),
                    conversation_id: Some("conversation-1".into()),
                    run_id: None,
                },
                &reference,
            )
            .await
            .unwrap();
        assert_eq!(artifact.value["calendar_id"], "calendar-1");
        assert_eq!(artifact.value["event"]["id"], "event-1");
        assert_eq!(artifact.metadata.validation, ArtifactValidation::Validated);
        assert_eq!(
            artifact.metadata.provenance.source,
            "google.calendar.create_event"
        );
    }

    #[tokio::test]
    async fn resolves_datetime_artifact_through_registry_scoped_access() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let access = agent_artifacts::ArtifactAccessContext {
            principal_id: "user-1".into(),
            conversation_id: Some("conversation-1".into()),
            run_id: None,
        };
        let descriptor = store
            .create(
                &access,
                NewArtifact {
                    type_id: "temporal.resolved_datetime".into(),
                    schema_version: 1,
                    description: "Resolved event start".into(),
                    scope: ArtifactScope::Conversation {
                        conversation_id: "conversation-1".into(),
                    },
                    provenance: ArtifactProvenance {
                        source: "test".into(),
                        run_id: None,
                        parents: Vec::new(),
                    },
                    validation: ArtifactValidation::Validated,
                    expires_at: None,
                    value: json!({
                        "datetime": "2026-12-02T09:30:00.000+01:00",
                        "date": "2026-12-02",
                        "timezone": "Europe/Madrid",
                        "utc_offset": "+01:00",
                        "abbreviation": "CET",
                        "unix_timestamp": 1796200200_i64,
                        "unix_timestamp_millis": 1796200200000_i64,
                        "original_expression": "2026-12-02 09:30",
                        "resolved_at": "2026-12-01T12:00:00Z",
                        "interpretation": {
                            "kind": "parsed_expression",
                            "timezone": "Europe/Madrid"
                        }
                    }),
                },
            )
            .await
            .unwrap();

        let mut registry = ToolRegistry::new(store);
        registry
            .register(
                ToolDefinition {
                    name: "resolve".into(),
                    description: "Resolve a datetime artifact".into(),
                    parameters: json!({"type":"object"}),
                },
                ResolveArtifact,
            )
            .unwrap();
        let context = ToolContext {
            user_id: Some("user-1".into()),
            conversation_id: Some("conversation-1".into()),
            run_id: None,
            ..ToolContext::default()
        };
        let result = registry
            .execute(
                &context,
                "resolve",
                json!({"start_artifact":descriptor.reference}),
            )
            .await
            .unwrap();

        assert_eq!(result, "2026-12-02T09:30:00.000+01:00");
    }
}
