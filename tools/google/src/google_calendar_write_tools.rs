//! Agent-facing Google Calendar event creation and update tools.
use crate::{GoogleCalendarRuntimeConfig, calendar::GoogleCalendarClient};
use agent_runtime::{
    ArtifactProvenance, ArtifactRef, ArtifactScope, ArtifactValidation, NewArtifact, Tool,
    ToolContext, ToolError,
};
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
        let calendar_id =
            required_string(&arguments, "calendar_id", "google_calendar_create_event")?;
        let summary = required_string(&arguments, "summary", "google_calendar_create_event")?;
        let has_start_artifact = arguments.get("start_artifact").is_some();
        let has_end_artifact = arguments.get("end_artifact").is_some();
        let (start, end) = match (has_start_artifact, has_end_artifact) {
            (true, true) => (
                resolve_datetime_artifact(
                    context,
                    &arguments,
                    "start_artifact",
                    "google_calendar_create_event",
                )
                .await?,
                resolve_datetime_artifact(
                    context,
                    &arguments,
                    "end_artifact",
                    "google_calendar_create_event",
                )
                .await?,
            ),
            (false, false) => (
                required_datetime(&arguments, "start", "google_calendar_create_event")?.to_owned(),
                required_datetime(&arguments, "end", "google_calendar_create_event")?.to_owned(),
            ),
            _ => {
                return invalid(
                    "google_calendar_create_event",
                    "provide both start_artifact and end_artifact",
                );
            }
        };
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
        let artifact = store_calendar_event_artifact(context, &public_id, &event, "create").await;
        let mut response = json!({"calendar_id": public_id, "event": event});
        if let Some(artifact) = artifact {
            response["artifact"] = artifact;
        }
        serde_json::to_string_pretty(&response)
            .map_err(|error| ToolError::Execution(error.to_string()))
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
        let calendar_id =
            required_string(&arguments, "calendar_id", "google_calendar_update_event")?;
        let event_id = required_string(&arguments, "event_id", "google_calendar_update_event")?;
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
        let start = arguments.get("start").and_then(|value| value.as_str());
        let end = arguments.get("end").and_then(|value| value.as_str());
        if start.is_some() != end.is_some() {
            return invalid(
                "google_calendar_update_event",
                "provide both 'start' and 'end' when changing event time",
            );
        }
        if let (Some(start), Some(end)) = (start, end) {
            if parse_datetime(start, "start", "google_calendar_update_event")?
                >= parse_datetime(end, "end", "google_calendar_update_event")?
            {
                return invalid(
                    "google_calendar_update_event",
                    "'start' must be earlier than 'end'",
                );
            }
            patch.insert("start".into(), json!({"dateTime": start}));
            patch.insert("end".into(), json!({"dateTime": end}));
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
                event_id,
                Value::Object(patch),
            )
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        tracing::info!(
            audit_event = "google_calendar_event_write",
            operation = "update",
            user_id = context.user_id.as_deref().unwrap_or("unknown"),
            calendar_id = %public_id,
            event_id = updated.get("id").and_then(|value| value.as_str()).unwrap_or(event_id),
            "Google Calendar event write completed"
        );
        let event = public_event(updated);
        let artifact = store_calendar_event_artifact(context, &public_id, &event, "update").await;
        let mut response = json!({"calendar_id": public_id, "event": event});
        if let Some(artifact) = artifact {
            response["artifact"] = artifact;
        }
        serde_json::to_string_pretty(&response)
            .map_err(|error| ToolError::Execution(error.to_string()))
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

/// Stores the provider-confirmed event as a typed artifact after the external
/// write has succeeded. Artifact persistence is best-effort here: returning a
/// tool error after a successful calendar write could cause the model to retry
/// and create a duplicate event.
async fn store_calendar_event_artifact(
    context: &ToolContext,
    calendar_id: &str,
    event: &Value,
    operation: &str,
) -> Option<Value> {
    let access = context.artifacts.as_ref()?;
    let scope = context
        .conversation_id
        .as_ref()
        .map(|conversation_id| ArtifactScope::Conversation {
            conversation_id: conversation_id.clone(),
        })
        .or_else(|| context.run_id.map(|run_id| ArtifactScope::Run { run_id }))?;

    match access
        .create(NewArtifact {
            type_id: "google.calendar_event".into(),
            schema_version: 1,
            description: format!("Google Calendar event {}", operation),
            scope,
            provenance: ArtifactProvenance {
                source: format!("google.calendar.{operation}_event"),
                run_id: context.run_id,
                parents: Vec::new(),
            },
            validation: ArtifactValidation::Validated,
            expires_at: None,
            value: json!({
                "calendar_id": calendar_id,
                "event": event
            }),
        })
        .await
    {
        Ok(descriptor) => match serde_json::to_value(descriptor) {
            Ok(value) => Some(value),
            Err(error) => {
                tracing::warn!(%error, "could not serialize Google Calendar event artifact descriptor");
                None
            }
        },
        Err(error) => {
            tracing::warn!(%error, "Google Calendar event succeeded but artifact persistence failed");
            None
        }
    }
}

async fn resolve_datetime_artifact(
    context: &ToolContext,
    arguments: &Value,
    name: &str,
    tool: &str,
) -> Result<String, ToolError> {
    let reference: ArtifactRef =
        serde_json::from_value(arguments.get(name).cloned().ok_or_else(|| {
            ToolError::InvalidArguments {
                tool_name: tool.into(),
                errors: vec![format!("'{name}' is required.")],
            }
        })?)
        .map_err(|error| ToolError::InvalidArguments {
            tool_name: tool.into(),
            errors: vec![format!(
                "'{name}' is not a valid artifact reference: {error}"
            )],
        })?;
    if reference.type_id != "temporal.resolved_datetime" {
        return invalid(
            tool,
            &format!("'{name}' must reference a temporal.resolved_datetime artifact"),
        );
    }
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Execution("artifact access is not configured for this tool call".into())
    })?;
    let artifact = access
        .get(&reference)
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
    let datetime = artifact
        .value
        .get("datetime")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Execution(format!("'{name}' artifact has no datetime value")))?
        .to_owned();
    parse_datetime(&datetime, name, tool)?;
    Ok(datetime)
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
fn required_datetime<'a>(args: &'a Value, name: &str, tool: &str) -> Result<&'a str, ToolError> {
    let value = required_string(args, name, tool)?;
    parse_datetime(value, name, tool)?;
    Ok(value)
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
    use agent_runtime::{
        ArtifactAccessContext, ArtifactProvenance, ArtifactScope, ArtifactStore,
        ArtifactValidation, InMemoryArtifactStore, NewArtifact, ToolDefinition, ToolDispatcher,
        ToolRegistry,
    };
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
            )
            .await
            .ok_or_else(|| ToolError::Execution("artifact was not created".into()))?;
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
            resolve_datetime_artifact(context, &arguments, "start_artifact", "test").await
        }
    }

    #[tokio::test]
    async fn calendar_write_result_is_stored_as_a_scoped_artifact() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let mut registry = ToolRegistry::new().with_artifact_store(store.clone());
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
        let access = agent_runtime::ArtifactAccessContext {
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
                    value: json!({"datetime":"2026-12-02T09:30:00.000+01:00"}),
                },
            )
            .await
            .unwrap();

        let mut registry = ToolRegistry::new().with_artifact_store(store);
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
