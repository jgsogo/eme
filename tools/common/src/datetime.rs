//! Date and time tools, including timezone conversion and calendar calculations.

mod types;
pub(crate) use types::*;

use agent_artifacts::{
    ArtifactProvenance, ArtifactRef, ArtifactScope, ArtifactValidation, NewArtifact,
};
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::{Value, json};
fn output(v: Value) -> Result<String, ToolError> {
    serde_json::to_string_pretty(&v).map_err(|e| ToolError::Execution(e.to_string()))
}
pub(crate) async fn artifact_output(
    context: &ToolContext,
    type_id: &str,
    description: &str,
    value: Value,
) -> Result<String, ToolError> {
    artifact_output_with_parents(context, type_id, description, value, Vec::new()).await
}

pub(crate) async fn artifact_output_with_parents(
    context: &ToolContext,
    type_id: &str,
    description: &str,
    value: Value,
    parents: Vec<ArtifactRef>,
) -> Result<String, ToolError> {
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Configuration(
            "date and time tools require authenticated scoped artifact access".into(),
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
                "date and time tools require a trusted conversation or run scope".into(),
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
            description: description.into(),
            scope,
            provenance: ArtifactProvenance {
                source: "common.temporal".into(),
                run_id: context.run_id,
                parents,
            },
            validation: ArtifactValidation::Validated,
            expires_at,
            value,
        })
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
    output(json!({ "artifact": descriptor }))
}

pub(crate) async fn resolve_datetime_artifact(
    context: &ToolContext,
    arguments: &Value,
    name: &str,
) -> Result<(DateTime<Utc>, ArtifactRef, String), ToolError> {
    let reference: ArtifactRef =
        serde_json::from_value(arguments.get(name).cloned().ok_or_else(|| {
            ToolError::Execution(format!(
                "'{name}' must be a temporal.resolved_datetime artifact reference"
            ))
        })?)
        .map_err(|error| {
            ToolError::Execution(format!("invalid artifact reference '{name}': {error}"))
        })?;
    if reference.type_id != "temporal.resolved_datetime" {
        return Err(ToolError::Execution(format!(
            "'{name}' must reference temporal.resolved_datetime"
        )));
    }
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Configuration(
            "temporal tools require authenticated scoped artifact access".into(),
        )
    })?;
    let artifact = access.get(&reference).await.map_err(|error| {
        ToolError::Execution(format!("cannot access '{name}' artifact: {error}"))
    })?;
    let datetime = artifact
        .value
        .get("datetime")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Execution(format!("'{name}' artifact has no datetime")))?;
    let timezone = artifact
        .value
        .get("timezone")
        .and_then(Value::as_str)
        .unwrap_or("UTC")
        .to_owned();
    let instant = DateTime::parse_from_rfc3339(datetime)
        .map_err(|error| {
            ToolError::Execution(format!(
                "'{name}' artifact contains an invalid datetime: {error}"
            ))
        })?
        .with_timezone(&Utc);
    Ok((instant, reference, timezone))
}

pub(crate) async fn resolve_date_artifact(
    context: &ToolContext,
    arguments: &Value,
    name: &str,
) -> Result<(NaiveDate, ArtifactRef), ToolError> {
    let reference: ArtifactRef =
        serde_json::from_value(arguments.get(name).cloned().ok_or_else(|| {
            ToolError::Execution(format!(
                "'{name}' must be a temporal.resolved_date artifact reference"
            ))
        })?)
        .map_err(|error| {
            ToolError::Execution(format!("invalid artifact reference '{name}': {error}"))
        })?;
    if reference.type_id != "temporal.resolved_date" {
        return Err(ToolError::Execution(format!(
            "'{name}' must reference temporal.resolved_date"
        )));
    }
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Configuration(
            "temporal tools require authenticated scoped artifact access".into(),
        )
    })?;
    let artifact = access.get(&reference).await.map_err(|error| {
        ToolError::Execution(format!("cannot access '{name}' artifact: {error}"))
    })?;
    let date = artifact
        .value
        .get("date")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Execution(format!("'{name}' artifact has no date")))?;
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|error| {
        ToolError::Execution(format!(
            "'{name}' artifact contains an invalid date: {error}"
        ))
    })?;
    Ok((date, reference))
}

fn req<'a>(a: &'a Value, k: &str) -> Result<&'a str, ToolError> {
    a.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::Execution(format!("'{k}' must be a non-empty string")))
}
fn tz(s: &str) -> Result<Tz, ToolError> {
    s.parse()
        .map_err(|_| ToolError::Execution(format!("unknown IANA timezone '{s}'")))
}
fn naive(s: &str) -> Result<NaiveDateTime, ToolError> {
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(d) = NaiveDateTime::parse_from_str(s, f) {
            return Ok(d);
        }
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map(|d| d.and_hms_opt(0, 0, 0).unwrap())
        .map_err(|e| ToolError::Execution(format!("invalid datetime '{s}': {e}")))
}
fn instant(s: &str, z: Tz) -> Result<DateTime<Utc>, ToolError> {
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Ok(d.with_timezone(&Utc));
    }
    z.from_local_datetime(&naive(s)?)
        .single()
        .map(|d| d.with_timezone(&Utc))
        .ok_or_else(|| {
            ToolError::Execution(format!(
                "local datetime ambiguous or nonexistent in {}",
                z.name()
            ))
        })
}
#[async_trait]
impl Tool for CurrentDateTime {
    async fn execute(&self, context: &ToolContext, _: Value) -> Result<String, ToolError> {
        let now = Utc::now();
        artifact_output(
            context,
            "temporal.resolved_datetime",
            "Current date and time",
            json!({
                "datetime": now.to_rfc3339_opts(SecondsFormat::Millis, true),
                "date": now.date_naive().to_string(),
                "timezone": "UTC",
                "utc_offset": "+00:00",
                "abbreviation": "UTC",
                "unix_timestamp": now.timestamp(),
                "unix_timestamp_millis": now.timestamp_millis(),
                "resolved_at": now.to_rfc3339(),
                "interpretation": { "kind": "clock", "timezone": "UTC" }
            }),
        )
        .await
    }
}
#[async_trait]
impl Tool for GetTimezone {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let timezone = tz(arguments
            .get("timezone")
            .and_then(Value::as_str)
            .unwrap_or("UTC"))?;
        let now = Utc::now().with_timezone(&timezone);
        artifact_output(
            context,
            "temporal.resolved_datetime",
            "Current date and time in requested timezone",
            json!({
                "datetime": now.to_rfc3339_opts(SecondsFormat::Millis, false),
                "date": now.date_naive().to_string(),
                "timezone": timezone.name(),
                "utc_offset": now.offset().to_string(),
                "abbreviation": now.format("%Z").to_string(),
                "unix_timestamp": now.timestamp(),
                "unix_timestamp_millis": now.timestamp_millis(),
                "resolved_at": Utc::now().to_rfc3339(),
                "interpretation": { "kind": "clock", "timezone": timezone.name() }
            }),
        )
        .await
    }
}
#[async_trait]
impl Tool for ConvertTimezone {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let (source, parent, source_timezone) =
            resolve_datetime_artifact(context, &arguments, "datetime").await?;
        let target_timezone = tz(req(&arguments, "to_timezone")?)?;
        let converted = source.with_timezone(&target_timezone);
        let source_artifact = context
            .artifacts
            .as_ref()
            .ok_or_else(|| {
                ToolError::Configuration(
                    "temporal tools require authenticated scoped artifact access".into(),
                )
            })?
            .get(&parent)
            .await
            .map_err(|error| {
                ToolError::Execution(format!("cannot access source datetime artifact: {error}"))
            })?;
        let derived_at = Utc::now().to_rfc3339();
        artifact_output_with_parents(
            context,
            "temporal.resolved_datetime",
            "Timezone-converted datetime",
            json!({
                "datetime": converted.to_rfc3339_opts(SecondsFormat::Millis, false),
                "date": converted.date_naive().to_string(),
                "timezone": target_timezone.name(),
                "utc_offset": converted.offset().to_string(),
                "abbreviation": converted.format("%Z").to_string(),
                "unix_timestamp": converted.timestamp(),
                "unix_timestamp_millis": converted.timestamp_millis(),
                "original_expression": source_artifact.value.get("original_expression"),
                "resolved_at": source_artifact.value.get("resolved_at"),
                "interpretation": source_artifact.value.get("interpretation"),
                "transformation": {
                    "kind": "timezone_conversion",
                    "source_timezone": source_timezone,
                    "target_timezone": target_timezone.name(),
                    "derived_at": derived_at
                }
            }),
            vec![parent],
        )
        .await
    }
}
#[async_trait]
impl Tool for CalculateDateDifference {
    async fn execute(&self, context: &ToolContext, a: Value) -> Result<String, ToolError> {
        let (s, start_ref, _) = resolve_datetime_artifact(context, &a, "start").await?;
        let (e, end_ref, _) = resolve_datetime_artifact(context, &a, "end").await?;
        let n = e.signed_duration_since(s).num_seconds();
        artifact_output_with_parents(context, "temporal.date_difference", "Date and time difference",
            json!({"start":s.to_rfc3339(),"end":e.to_rfc3339(),"difference_seconds":n,"difference_days":n as f64/86400.0,"calendar_days":e.date_naive().signed_duration_since(s.date_naive()).num_days(),"absolute_seconds":n.unsigned_abs()}),
            vec![start_ref, end_ref],
        ).await
    }
}
#[async_trait]
impl Tool for GetDateInfo {
    async fn execute(&self, context: &ToolContext, a: Value) -> Result<String, ToolError> {
        let (d, parent) = resolve_date_artifact(context, &a, "date").await?;
        let w = d.iso_week();
        let next = if d.month() == 12 {
            NaiveDate::from_ymd_opt(d.year() + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(d.year(), d.month() + 1, 1)
        }
        .unwrap();
        let leap = d.year() % 4 == 0 && (d.year() % 100 != 0 || d.year() % 400 == 0);
        artifact_output_with_parents(context, "temporal.date_info", "Calendar date information",
            json!({"date":d.to_string(),"weekday":d.format("%A").to_string(),"weekday_number_monday":d.weekday().number_from_monday(),"day_of_year":d.ordinal(),"iso_week":w.week(),"iso_week_year":w.year(),"month":d.month(),"month_name":d.format("%B").to_string(),"days_in_month":(next-d).num_days()+d.day() as i64-1,"year":d.year(),"leap_year":leap,"days_in_year":if leap{366}else{365}}),
            vec![parent],
        ).await
    }
}
#[async_trait]
impl Tool for ParseDateTime {
    async fn execute(&self, context: &ToolContext, a: Value) -> Result<String, ToolError> {
        let s = req(&a, "value")?;
        let z = tz(a.get("timezone").and_then(Value::as_str).unwrap_or("UTC"))?;
        let d = if let Some(f) = a.get("format").and_then(Value::as_str) {
            let n = NaiveDateTime::parse_from_str(s, f)
                .or_else(|_| {
                    NaiveDate::parse_from_str(s, f).map(|d| d.and_hms_opt(0, 0, 0).unwrap())
                })
                .map_err(|e| ToolError::Execution(format!("cannot parse '{s}' with '{f}': {e}")))?;
            z.from_local_datetime(&n)
                .single()
                .map(|d| d.with_timezone(&Utc))
                .ok_or_else(|| {
                    ToolError::Execution("local datetime ambiguous or nonexistent".into())
                })?
        } else {
            instant(s, z)?
        };
        let local = d.with_timezone(&z);
        let datetime = local.to_rfc3339_opts(SecondsFormat::Millis, false);
        let resolved_at = Utc::now().to_rfc3339();
        // Artifact references are the sole output contract: exact values stay in
        // the store and are resolved by trusted consumers or bounded inspection.
        let access = context.artifacts.as_ref().ok_or_else(|| {
            ToolError::Configuration(
                "datetime parsing requires authenticated scoped artifact access".into(),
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
                    "datetime parsing requires a trusted conversation or run scope".into(),
                )
            })?;
            (
                ArtifactScope::Run { run_id },
                Some(Utc::now() + chrono::Duration::hours(24)),
            )
        };
        let descriptor = access
            .create(NewArtifact {
                type_id: "temporal.resolved_datetime".into(),
                schema_version: 1,
                description: format!("Resolved instant in {}", z.name()),
                scope,
                provenance: ArtifactProvenance {
                    source: "common.datetime.parse_datetime".into(),
                    run_id: context.run_id,
                    parents: Vec::new(),
                },
                validation: ArtifactValidation::Validated,
                // A resolved date is conversation context: later turns must reuse
                // the original interpretation instead of re-parsing a relative date.
                // One-shot executions without a conversation remain run-scoped.
                expires_at,
                value: json!({
                    "datetime": datetime,
                    "date": local.date_naive().to_string(),
                    "timezone": z.name(),
                    "utc_offset": local.offset().to_string(),
                    "abbreviation": local.format("%Z").to_string(),
                    "unix_timestamp": d.timestamp(),
                    "unix_timestamp_millis": d.timestamp_millis(),
                    "original_expression": s,
                    "resolved_at": resolved_at,
                    "interpretation": {
                        "kind": "parsed_expression",
                        "timezone": z.name(),
                        "original_expression": s
                    }
                }),
            })
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        output(json!({"artifact": descriptor}))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use agent_artifacts::InMemoryArtifactStore;
    use agent_runtime::{ToolDefinition, ToolDispatcher, ToolRegistry};
    use std::sync::Arc;

    async fn execute<T: Tool + 'static>(name: &str, tool: T, mut arguments: Value) -> Value {
        let mut registry = ToolRegistry::new(Arc::new(InMemoryArtifactStore::new()));
        registry
            .register(
                ToolDefinition {
                    name: "parse_datetime".into(),
                    description: "Parse a datetime".into(),
                    parameters: json!({"type": "object"}),
                },
                ParseDateTime,
            )
            .unwrap();
        registry
            .register(
                ToolDefinition {
                    name: "parse_date".into(),
                    description: "Parse a calendar date".into(),
                    parameters: json!({"type": "object"}),
                },
                ParseDate,
            )
            .unwrap();
        let context = ToolContext {
            user_id: Some("user-1".into()),
            conversation_id: Some("conversation-1".into()),
            run_id: Some(uuid::Uuid::new_v4()),
            ..ToolContext::default()
        };
        let keys: &[&str] = match name {
            "convert" => &["datetime"],
            "difference" => &["start", "end"],
            "date_info" => &["date"],
            _ => &[],
        };
        if name == "convert" {
            arguments.as_object_mut().unwrap().remove("from_timezone");
        }
        for key in keys {
            let raw = arguments[*key]
                .as_str()
                .expect("test supplies a raw date string")
                .to_owned();
            let timezone = if name == "convert" {
                "Europe/Madrid"
            } else {
                "UTC"
            };
            let parser = if name == "date_info" {
                "parse_date"
            } else {
                "parse_datetime"
            };
            let parser_arguments = if name == "date_info" {
                json!({"value": raw})
            } else {
                json!({"value": raw, "timezone": timezone})
            };
            let parsed = registry
                .execute(&context, parser, parser_arguments)
                .await
                .unwrap();
            let parsed: Value = serde_json::from_str(&parsed).unwrap();
            arguments[*key] = parsed["artifact"]["reference"].clone();
        }
        registry
            .register(
                ToolDefinition {
                    name: name.into(),
                    description: "Test temporal tool".into(),
                    parameters: json!({"type": "object"}),
                },
                tool,
            )
            .unwrap();
        let result = registry.execute(&context, name, arguments).await.unwrap();
        let result: Value = serde_json::from_str(&result).unwrap();
        let reference = result["artifact"]["reference"].clone();
        let inspected = registry
            .execute(
                &context,
                "artifact.inspect",
                json!({"reference": reference}),
            )
            .await
            .unwrap();
        serde_json::from_str::<Value>(&inspected).unwrap()["preview"].clone()
    }
    #[tokio::test]
    async fn timezone_conversion() {
        let v = execute("convert", ConvertTimezone, json!({"datetime":"2026-01-15T12:00:00","from_timezone":"Europe/Madrid","to_timezone":"America/New_York"})).await;
        assert_eq!(v["datetime"], "2026-01-15T06:00:00.000-05:00");
        assert_eq!(v["timezone"], "America/New_York");
        assert_eq!(v["unix_timestamp"], 1768474800);
        assert_eq!(v["original_expression"], "2026-01-15T12:00:00");
        assert_eq!(v["interpretation"]["kind"], "parsed_expression");
        assert_eq!(v["transformation"]["kind"], "timezone_conversion");
        assert_eq!(v["transformation"]["source_timezone"], "Europe/Madrid");
        assert_eq!(v["transformation"]["target_timezone"], "America/New_York");
        assert!(v["resolved_at"].is_string());
        assert!(v["transformation"]["derived_at"].is_string());
    }
    #[tokio::test]
    async fn leap_day_difference() {
        let v = execute(
            "difference",
            CalculateDateDifference,
            json!({"start":"2024-02-28","end":"2024-03-01"}),
        )
        .await;
        assert_eq!(v["difference_seconds"], 172800);
        assert_eq!(v["difference_days"], 2.0);
        assert_eq!(v["calendar_days"], 2);
        assert_eq!(v["absolute_seconds"], 172800);
    }
    #[tokio::test]
    async fn calendar_metadata() {
        let v = execute("date_info", GetDateInfo, json!({"date":"2024-02-29"})).await;
        assert_eq!(v["date"], "2024-02-29");
        assert_eq!(v["leap_year"], true);
        assert_eq!(v["days_in_year"], 366);
        assert_eq!(v["day_of_year"], 60);
        assert_eq!(v["days_in_month"], 29);
    }
    #[tokio::test]
    async fn custom_parse_requires_artifact_access() {
        assert!(ParseDateTime.execute(&ToolContext::default(), json!({"value":"15/01/2026 12:30","format":"%d/%m/%Y %H:%M","timezone":"Europe/Madrid"})).await.is_err());
    }

    #[tokio::test]
    async fn parsed_datetime_returns_a_scoped_artifact_reference() {
        use agent_artifacts::InMemoryArtifactStore;
        use agent_runtime::{ToolDispatcher, ToolRegistry};
        use std::sync::Arc;

        let store = Arc::new(InMemoryArtifactStore::new());
        let mut registry = ToolRegistry::new(store.clone());
        registry
            .register(
                agent_runtime::ToolDefinition {
                    name: "parse_datetime".into(),
                    description: "Parse a datetime".into(),
                    parameters: json!({"type":"object"}),
                },
                ParseDateTime,
            )
            .unwrap();
        let context = ToolContext {
            user_id: Some("user-1".into()),
            conversation_id: Some("conversation-1".into()),
            run_id: Some(uuid::Uuid::new_v4()),
            ..ToolContext::default()
        };

        let result = registry
            .execute(
                &context,
                "parse_datetime",
                json!({"value":"2026-12-02T09:30:00","timezone":"Europe/Madrid"}),
            )
            .await
            .unwrap();
        let result: Value = serde_json::from_str(&result).unwrap();

        assert!(result.get("date").is_none());
        assert_eq!(
            result["artifact"]["reference"]["type_id"],
            "temporal.resolved_datetime"
        );
        assert_eq!(result["artifact"]["validation"], "validated");
        assert!(result["artifact"]["expires_at"].is_null());

        // The resolved value must remain available to a later run in the same
        // conversation. Re-parsing a relative date in that later run could change it.
        let reference: agent_artifacts::ArtifactRef =
            serde_json::from_value(result["artifact"]["reference"].clone()).unwrap();
        let later_run_inspection = registry
            .execute(
                &ToolContext {
                    user_id: Some("user-1".into()),
                    conversation_id: Some("conversation-1".into()),
                    run_id: Some(uuid::Uuid::new_v4()),
                    ..ToolContext::default()
                },
                "artifact.inspect",
                json!({"reference": reference}),
            )
            .await
            .unwrap();
        let later_run_inspection: Value = serde_json::from_str(&later_run_inspection).unwrap();
        assert_eq!(later_run_inspection["preview"]["date"], "2026-12-02");

        let one_shot_run_id = uuid::Uuid::new_v4();
        let one_shot = registry
            .execute(
                &ToolContext {
                    user_id: Some("user-1".into()),
                    run_id: Some(one_shot_run_id),
                    ..ToolContext::default()
                },
                "parse_datetime",
                json!({"value":"2026-12-03T10:00:00","timezone":"Europe/Madrid"}),
            )
            .await
            .unwrap();
        let one_shot: Value = serde_json::from_str(&one_shot).unwrap();
        assert!(one_shot["artifact"]["expires_at"].is_string());

        let one_shot_inspection = registry
            .execute(
                &ToolContext {
                    user_id: Some("user-1".into()),
                    run_id: Some(one_shot_run_id),
                    ..ToolContext::default()
                },
                "artifact.inspect",
                json!({"reference": one_shot["artifact"]["reference"]}),
            )
            .await
            .unwrap();
        let one_shot_inspection: Value = serde_json::from_str(&one_shot_inspection).unwrap();
        assert_eq!(one_shot_inspection["preview"]["date"], "2026-12-03");
    }
}

#[async_trait]
impl Tool for ParseDate {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let expression = req(&arguments, "value")?;
        let date = if let Some(format) = arguments.get("format").and_then(Value::as_str) {
            NaiveDate::parse_from_str(expression, format).map_err(|error| {
                ToolError::Execution(format!(
                    "cannot parse '{expression}' with '{format}': {error}"
                ))
            })?
        } else {
            NaiveDate::parse_from_str(expression, "%Y-%m-%d").map_err(|error| {
                ToolError::Execution(format!(
                    "invalid date '{expression}'; expected YYYY-MM-DD: {error}"
                ))
            })?
        };
        artifact_output(
            context,
            "temporal.resolved_date",
            "Resolved calendar date",
            json!({
                "date": date.to_string(),
                "original_expression": expression,
                "resolved_at": Utc::now().to_rfc3339(),
                "interpretation": {
                    "kind": "parsed_date",
                    "original_expression": expression
                }
            }),
        )
        .await
    }
}
