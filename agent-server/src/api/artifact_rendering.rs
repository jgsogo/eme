//! Deterministic presentation of validated artifact facts.
use agent_artifacts::{Artifact, ArtifactValidation};
use chrono::{DateTime, NaiveDate};

/// Render validated facts using an artifact-provided, declarative presentation contract.
///
/// The contract lives under `_presentation` in the payload:
/// `{"title":"...","fields":[{"label":"...","path":"..."}]}`.
/// Only scalar values are rendered. Paths are dot-separated object keys; arrays,
/// nested objects, missing values, and unvalidated artifacts are never displayed.
pub(super) fn render(artifact: &Artifact) -> Option<String> {
    if artifact.metadata.validation != ArtifactValidation::Validated {
        return None;
    }
    render_declared(&artifact.value).or_else(|| match artifact.metadata.type_id.as_str() {
        "temporal.resolved_datetime" => render_datetime(&artifact.value),
        "google.calendar_event" => render_calendar_event(&artifact.value),
        _ => None,
    })
}

fn render_declared(value: &serde_json::Value) -> Option<String> {
    let presentation = value.get("_presentation")?.as_object()?;
    let title = presentation.get("title")?.as_str()?.trim();
    if title.is_empty() || title.len() > 160 {
        return None;
    }
    let fields = presentation.get("fields")?.as_array()?;
    if fields.is_empty() || fields.len() > 8 {
        return None;
    }

    let mut rendered = title.to_owned();
    let mut rendered_fields = 0;
    for field in fields {
        let Some(label) = field.get("label").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(path) = field.get("path").and_then(|v| v.as_str()) else {
            continue;
        };
        if label.trim().is_empty() || label.len() > 64 || path.len() > 256 {
            continue;
        }
        let Some(value) = scalar_at_path(value, path) else {
            continue;
        };
        rendered.push_str(&format!(" — {}: {}", label.trim(), value));
        rendered_fields += 1;
    }
    (rendered_fields > 0).then_some(rendered)
}

fn scalar_at_path<'a>(value: &'a serde_json::Value, path: &str) -> Option<String> {
    let mut current = value;
    for segment in path.split('.') {
        if segment.is_empty() || segment == "_presentation" {
            return None;
        }
        current = current.get(segment)?;
    }
    match current {
        serde_json::Value::String(value) if !value.trim().is_empty() && value.len() <= 512 => {
            Some(value.trim().to_owned())
        }
        serde_json::Value::Number(value) => Some(value.to_string()),
        serde_json::Value::Bool(value) => Some(value.to_string()),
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
    use agent_artifacts::{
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
    fn renders_declared_fields_for_an_unregistered_artifact_type() {
        let artifact = artifact(
            "research.summary",
            serde_json::json!({
                "title": "Quarterly research",
                "count": 3,
                "status": "complete",
                "_presentation": {
                    "title": "Research summary",
                    "fields": [
                        {"label": "Status", "path": "status"},
                        {"label": "Documents", "path": "count"}
                    ]
                }
            }),
        );
        assert_eq!(
            render(&artifact).as_deref(),
            Some("Research summary — Status: complete — Documents: 3")
        );
    }

    #[test]
    fn declared_renderer_ignores_nested_and_unbounded_values() {
        let artifact = artifact(
            "research.summary",
            serde_json::json!({
                "nested": {"secret": "not rendered"},
                "items": ["not rendered"],
                "_presentation": {
                    "title": "Summary",
                    "fields": [
                        {"label": "Nested", "path": "nested"},
                        {"label": "Items", "path": "items"},
                        {"label": "Missing", "path": "missing"}
                    ]
                }
            }),
        );
        assert!(render(&artifact).is_none());
    }

    #[test]
    fn renders_web_search_summary_without_exposing_result_payloads() {
        let artifact = artifact(
            "web.search_results",
            serde_json::json!({
                "query": "Rust agent frameworks",
                "result_count": 2,
                "results": [{
                    "title": "An article",
                    "url": "https://example.com/article",
                    "content": "Untrusted page content must not be rendered here."
                }],
                "_presentation": {
                    "title": "Web search results",
                    "fields": [
                        {"label": "Query", "path": "query"},
                        {"label": "Results", "path": "result_count"}
                    ]
                }
            }),
        );

        let rendered = render(&artifact).unwrap();
        assert_eq!(
            rendered,
            "Web search results — Query: Rust agent frameworks — Results: 2"
        );
        assert!(!rendered.contains("Untrusted page content"));
        assert!(!rendered.contains("https://example.com"));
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
    fn renders_note_artifact_as_a_reference_to_the_persisted_note() {
        let artifact = artifact(
            "notes.note",
            serde_json::json!({
                "note_id": "note-123",
                "title": "Science museum",
                "_presentation": {
                    "title": "Note",
                    "fields": [
                        {"label": "Title", "path": "title"}
                    ]
                }
            }),
        );
        assert_eq!(
            render(&artifact).as_deref(),
            Some("Note — Title: Science museum")
        );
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
