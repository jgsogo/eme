//! Deterministic presentation of validated artifact facts.
use agent_runtime::Artifact;
use chrono::{DateTime, NaiveDate};

/// Render an artifact only when its type and payload match a known contract.
pub(super) fn render(artifact: &Artifact) -> Option<String> {
    if artifact.metadata.validation != agent_runtime::ArtifactValidation::Validated {
        return None;
    }
    match artifact.metadata.type_id.as_str() {
        "temporal.resolved_datetime" => render_datetime(&artifact.value),
        "google.calendar_event" => render_calendar_event(&artifact.value),
        _ => None,
    }
}

fn render_datetime(value: &serde_json::Value) -> Option<String> {
    let date_text = value.get("date")?.as_str()?;
    let date = NaiveDate::parse_from_str(date_text, "%Y-%m-%d").ok()?;
    let time = DateTime::parse_from_rfc3339(value.get("datetime")?.as_str()?).ok()?;
    let timezone = value.get("timezone")?.as_str()?;
    Some(format!(
        "{} at {} ({})",
        date.format("%A, %-d %B %Y"),
        time.format("%H:%M"),
        timezone
    ))
}

fn render_calendar_event(value: &serde_json::Value) -> Option<String> {
    let event = value.get("event")?;
    let summary = event.get("summary")?.as_str()?.trim();
    if summary.is_empty() {
        return None;
    }
    let start = render_event_time(event.get("start")?)?;
    let end = event.get("end").and_then(render_event_time);
    let mut rendered = match end {
        Some(end) => format!("{} — {} to {}", summary, start, end),
        None => format!("{} — {}", summary, start),
    };
    if let Some(location) = event
        .get("location")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
    {
        rendered.push_str(&format!(" — {}", location));
    }
    Some(rendered)
}

fn render_event_time(value: &serde_json::Value) -> Option<String> {
    if let Some(datetime) = value.get("dateTime").and_then(|v| v.as_str()) {
        let parsed = DateTime::parse_from_rfc3339(datetime).ok()?;
        return Some(parsed.format("%A, %-d %B %Y at %H:%M %:z").to_string());
    }
    let date = value.get("date")?.as_str()?;
    let parsed = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    Some(parsed.format("%A, %-d %B %Y").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime::{
        ArtifactId, ArtifactMetadata, ArtifactProvenance, ArtifactScope, ArtifactValidation,
    };
    use chrono::Utc;

    fn artifact(type_id: &str, value: serde_json::Value) -> Artifact {
        Artifact {
            id: ArtifactId::new(),
            metadata: ArtifactMetadata {
                type_id: type_id.into(),
                schema_version: 1,
                revision: 1,
                description: "test".into(),
                owner_id: "user-1".into(),
                scope: ArtifactScope::Conversation {
                    conversation_id: "conversation-1".into(),
                },
                provenance: ArtifactProvenance {
                    source: "test".into(),
                    run_id: None,
                    parents: Vec::new(),
                },
                validation: ArtifactValidation::Validated,
                created_at: Utc::now(),
                expires_at: None,
            },
            value,
        }
    }

    #[test]
    fn renders_weekday_from_the_authoritative_date() {
        let artifact = artifact(
            "temporal.resolved_datetime",
            serde_json::json!({
                "date": "2026-12-02",
                "datetime": "2026-12-02T15:00:00+01:00",
                "timezone": "Europe/Madrid"
            }),
        );
        let rendered = render(&artifact).unwrap();
        assert!(rendered.contains("Wednesday, 2 December 2026"));
        assert!(rendered.contains("15:00"));
        assert!(rendered.contains("Europe/Madrid"));
    }

    #[test]
    fn renders_provider_confirmed_calendar_event() {
        let artifact = artifact(
            "google.calendar_event",
            serde_json::json!({
                "calendar_id": "calendar-1",
                "event": {
                    "summary": "Planning",
                    "start": {"dateTime": "2026-12-02T15:00:00+01:00"},
                    "end": {"dateTime": "2026-12-02T16:00:00+01:00"},
                    "location": "Office"
                }
            }),
        );
        let rendered = render(&artifact).unwrap();
        assert!(rendered.contains("Planning"));
        assert!(rendered.contains("Wednesday, 2 December 2026 at 15:00 +01:00"));
        assert!(rendered.contains("Office"));
    }

    #[test]
    fn does_not_render_unvalidated_or_unknown_artifacts() {
        let mut artifact = artifact(
            "temporal.resolved_datetime",
            serde_json::json!({
                "date": "2026-12-02", "datetime": "2026-12-02T15:00:00+01:00", "timezone": "Europe/Madrid"
            }),
        );
        artifact.metadata.validation = ArtifactValidation::Unverified;
        assert!(render(&artifact).is_none());
        artifact.metadata.validation = ArtifactValidation::Validated;
        artifact.metadata.type_id = "unknown.type".into();
        assert!(render(&artifact).is_none());
    }
}
