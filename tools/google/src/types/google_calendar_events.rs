//! Read-only Google Calendar events tool; event data is returned only through artifacts.

use crate::{
    GoogleCalendarRuntimeConfig,
    artifacts::{
        artifact_response, create_artifact, ensure_artifact_context, public_calendar_event,
        resolve_datetime_artifact,
    },
    calendar::GoogleCalendarClient,
};
use agent_artifacts::ArtifactRef;
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

pub(crate) struct GoogleCalendarEvents {
    runtime: Option<GoogleCalendarRuntimeConfig>,
}

impl GoogleCalendarEvents {
    pub(crate) fn new(runtime: Option<GoogleCalendarRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GoogleCalendarEvents {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        ensure_artifact_context(context)?;
        let calendar_id = required_string(&arguments, "calendar_id")?;
        let (time_min, start_ref) = resolve_datetime_artifact(
            context,
            &arguments,
            "start_artifact",
            "google_calendar_events",
        )
        .await?;
        let (time_max, end_ref) = resolve_datetime_artifact(
            context,
            &arguments,
            "end_artifact",
            "google_calendar_events",
        )
        .await?;
        if chrono::DateTime::parse_from_rfc3339(&time_min).unwrap()
            >= chrono::DateTime::parse_from_rfc3339(&time_max).unwrap()
        {
            return Err(invalid(
                "'start_artifact' must resolve to an instant before 'end_artifact'",
            ));
        }

        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ToolError::Configuration(
                "Google Calendar OAuth is not configured on this server.".into(),
            )
        })?;
        let user_id = context.user_id.as_deref().ok_or_else(|| {
            ToolError::Configuration("Google Calendar requires an authenticated EME user.".into())
        })?;
        let family_id = context
            .family
            .as_ref()
            .map(|family| family.family_id.as_str());
        let authorized = runtime
            .access
            .authorize_read(user_id, calendar_id, family_id)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        let token = runtime
            .refresh_access_token(authorized.calendar.connection_id, &authorized.refresh_token)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        let client = GoogleCalendarClient::from_access_token(token);
        let public_calendar_id = authorized.calendar.id.to_string();
        let events = client
            .events_for_period(
                &authorized.calendar.provider_calendar_id,
                &time_min,
                &time_max,
                &public_calendar_id,
            )
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;

        let mut event_refs = Vec::new();
        for event in events
            .get("events")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let event_id = event.get("id").and_then(Value::as_str).ok_or_else(|| {
                ToolError::Execution("Google Calendar returned an event without an ID".into())
            })?;
            let descriptor = create_artifact(
                context,
                "google.calendar_event",
                format!(
                    "Google Calendar event: {}",
                    event
                        .get("summary")
                        .and_then(Value::as_str)
                        .unwrap_or(event_id)
                ),
                "google.calendar.list_events".into(),
                vec![start_ref.clone(), end_ref.clone()],
                json!({ "calendar_id": public_calendar_id, "event": public_calendar_event(event) }),
            )
            .await?;
            let reference: ArtifactRef = serde_json::from_value(descriptor["reference"].clone())
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            event_refs.push(reference);
        }

        let collection = create_artifact(
            context,
            "google.calendar_event_collection",
            "Google Calendar events in the requested interval".into(),
            "google.calendar.list_events".into(),
            event_refs.clone(),
            json!({
                "calendar_id": public_calendar_id,
                "time_min": time_min,
                "time_max": time_max,
                "event_count": events.get("event_count").cloned().unwrap_or(json!(0)),
                "events": event_refs,
            }),
        )
        .await?;
        artifact_response(collection)
    }
}

fn required_string<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, ToolError> {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid(&format!("'{name}' must be a non-empty string")))
}

fn invalid(message: &str) -> ToolError {
    ToolError::InvalidArguments {
        tool_name: "google_calendar_events".into(),
        errors: vec![message.into()],
    }
}
