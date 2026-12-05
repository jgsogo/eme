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
    let schema_version = if type_id == "temporal.resolved_datetime" {
        2
    } else {
        1
    };
    let validation = validate_temporal_payload(type_id, schema_version, &value)?;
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
            schema_version,
            description: description.into(),
            scope,
            provenance: ArtifactProvenance {
                source: "common.temporal".into(),
                run_id: context.run_id,
                parents,
            },
            validation,
            expires_at,
            value,
        })
        .await
        .map_err(|error| ToolError::Execution(error.to_string()))?;
    output(json!({ "artifact": descriptor }))
}

/// Validate the versioned payload contract before a temporal artifact is trusted.
pub(crate) fn validate_temporal_payload(
    type_id: &str,
    schema_version: u32,
    value: &Value,
) -> Result<ArtifactValidation, ToolError> {
    let supported_version = match type_id {
        "temporal.resolved_datetime" => matches!(schema_version, 1 | 2),
        "temporal.resolved_date"
        | "temporal.date_difference"
        | "temporal.date_info"
        | "temporal.holidays" => schema_version == 1,
        _ => false,
    };
    if !supported_version {
        return Err(ToolError::Execution(format!(
            "unsupported schema version {schema_version} for '{type_id}'"
        )));
    }

    let string = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ToolError::Execution(format!("'{type_id}' payload requires '{name}'")))
    };
    let date = |name: &str| -> Result<NaiveDate, ToolError> {
        NaiveDate::parse_from_str(string(name)?, "%Y-%m-%d").map_err(|error| {
            ToolError::Execution(format!("'{type_id}' payload has invalid '{name}': {error}"))
        })
    };
    let timestamp = |name: &str| -> Result<DateTime<Utc>, ToolError> {
        DateTime::parse_from_rfc3339(string(name)?)
            .map(|value| value.with_timezone(&Utc))
            .map_err(|error| {
                ToolError::Execution(format!("'{type_id}' payload has invalid '{name}': {error}"))
            })
    };

    match type_id {
        "temporal.resolved_date" => {
            date("date")?;
            string("original_expression")?;
            timestamp("resolved_at")?;
            if value
                .pointer("/interpretation/kind")
                .and_then(Value::as_str)
                != Some("parsed_date")
            {
                return Err(ToolError::Execution(
                    "temporal.resolved_date requires interpretation.kind='parsed_date'".into(),
                ));
            }
        }
        "temporal.resolved_datetime" => {
            let datetime = DateTime::parse_from_rfc3339(string("datetime")?).map_err(|error| {
                ToolError::Execution(format!(
                    "invalid temporal.resolved_datetime datetime: {error}"
                ))
            })?;
            let timezone = tz(value
                .get("timezone")
                .and_then(Value::as_str)
                .unwrap_or("UTC"))?;
            let local = datetime.with_timezone(&timezone);

            if schema_version == 1 {
                // Schema v1 predates the complete metadata contract. Keep persisted
                // artifacts readable while validating every field that v1 supplied.
                if value
                    .get("date")
                    .and_then(Value::as_str)
                    .is_some_and(|date| date != local.date_naive().to_string())
                    || value
                        .get("utc_offset")
                        .and_then(Value::as_str)
                        .is_some_and(|offset| offset != local.offset().to_string())
                    || value
                        .get("abbreviation")
                        .and_then(Value::as_str)
                        .is_some_and(|abbreviation| abbreviation != local.format("%Z").to_string())
                    || value
                        .get("unix_timestamp")
                        .and_then(Value::as_i64)
                        .is_some_and(|timestamp| timestamp != datetime.timestamp())
                    || value
                        .get("unix_timestamp_millis")
                        .and_then(Value::as_i64)
                        .is_some_and(|timestamp| timestamp != datetime.timestamp_millis())
                {
                    return Err(ToolError::Execution(
                        "legacy temporal.resolved_datetime fields are inconsistent".into(),
                    ));
                }
                if value
                    .get("resolved_at")
                    .is_some_and(|resolved_at| !resolved_at.is_null())
                {
                    timestamp("resolved_at")?;
                }
                if value
                    .get("original_expression")
                    .is_some_and(|expression| !expression.is_null())
                {
                    string("original_expression")?;
                }
                if let Some(kind) = value
                    .pointer("/interpretation/kind")
                    .and_then(Value::as_str)
                    && !matches!(kind, "clock" | "parsed_expression")
                {
                    return Err(ToolError::Execution(
                        "legacy temporal.resolved_datetime has an invalid interpretation".into(),
                    ));
                }
            } else {
                if string("date")? != local.date_naive().to_string()
                    || string("utc_offset")? != local.offset().to_string()
                    || string("abbreviation")? != local.format("%Z").to_string()
                    || value.get("unix_timestamp").and_then(Value::as_i64)
                        != Some(datetime.timestamp())
                    || value.get("unix_timestamp_millis").and_then(Value::as_i64)
                        != Some(datetime.timestamp_millis())
                {
                    return Err(ToolError::Execution(
                        "temporal.resolved_datetime fields are inconsistent".into(),
                    ));
                }
                timestamp("resolved_at")?;
                let interpretation_kind = value
                    .pointer("/interpretation/kind")
                    .and_then(Value::as_str);
                if !matches!(interpretation_kind, Some("clock" | "parsed_expression")) {
                    return Err(ToolError::Execution(
                        "temporal.resolved_datetime requires a supported interpretation.kind"
                            .into(),
                    ));
                }
                tz(value
                    .pointer("/interpretation/timezone")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        ToolError::Execution(
                            "temporal.resolved_datetime requires interpretation.timezone".into(),
                        )
                    })?)?;
                if value
                    .get("original_expression")
                    .is_some_and(|expression| !expression.is_null())
                    && string("original_expression").is_err()
                {
                    return Err(ToolError::Execution(
                        "temporal.resolved_datetime original_expression must be non-empty".into(),
                    ));
                }
            }
        }
        "temporal.date_difference" => {
            let start = timestamp("start")?;
            let end = timestamp("end")?;
            let seconds = end.signed_duration_since(start).num_seconds();
            if value.get("difference_seconds").and_then(Value::as_i64) != Some(seconds)
                || value.get("absolute_seconds").and_then(Value::as_u64)
                    != Some(seconds.unsigned_abs())
                || value.get("calendar_days").and_then(Value::as_i64)
                    != Some(
                        end.date_naive()
                            .signed_duration_since(start.date_naive())
                            .num_days(),
                    )
            {
                return Err(ToolError::Execution(
                    "temporal.date_difference fields are inconsistent".into(),
                ));
            }
            let days = value
                .get("difference_days")
                .and_then(Value::as_f64)
                .ok_or_else(|| {
                    ToolError::Execution("temporal.date_difference requires difference_days".into())
                })?;
            if (days - seconds as f64 / 86_400.0).abs() > f64::EPSILON {
                return Err(ToolError::Execution(
                    "temporal.date_difference difference_days is inconsistent".into(),
                ));
            }
        }
        "temporal.date_info" => {
            let value_date = date("date")?;
            let week = value_date.iso_week();
            let leap = value_date.year() % 4 == 0
                && (value_date.year() % 100 != 0 || value_date.year() % 400 == 0);
            let days_in_month = match value_date.month() {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                _ if leap => 29,
                _ => 28,
            };
            if string("weekday")? != value_date.format("%A").to_string()
                || value.get("weekday_number_monday").and_then(Value::as_u64)
                    != Some(value_date.weekday().number_from_monday() as u64)
                || value.get("day_of_year").and_then(Value::as_u64)
                    != Some(value_date.ordinal() as u64)
                || value.get("iso_week").and_then(Value::as_u64) != Some(week.week() as u64)
                || value.get("iso_week_year").and_then(Value::as_i64) != Some(week.year() as i64)
                || value.get("month").and_then(Value::as_u64) != Some(value_date.month() as u64)
                || string("month_name")? != value_date.format("%B").to_string()
                || value.get("days_in_month").and_then(Value::as_i64) != Some(days_in_month as i64)
                || value.get("year").and_then(Value::as_i64) != Some(value_date.year() as i64)
                || value.get("leap_year").and_then(Value::as_bool) != Some(leap)
                || value.get("days_in_year").and_then(Value::as_u64)
                    != Some(if leap { 366 } else { 365 })
            {
                return Err(ToolError::Execution(
                    "temporal.date_info fields are inconsistent".into(),
                ));
            }
        }
        "temporal.holidays" => {
            let from = date("valid_from")?;
            let to = date("valid_to")?;
            if to < from
                || value.get("holidays").and_then(Value::as_array).is_none()
                || string("country_code").is_err()
                || !matches!(string("holiday_type")?, "public" | "school")
            {
                return Err(ToolError::Execution(
                    "temporal.holidays payload is incomplete or has an invalid range".into(),
                ));
            }
        }
        _ => {
            return Err(ToolError::Execution(format!(
                "no temporal artifact schema is registered for '{type_id}'"
            )));
        }
    }

    Ok(ArtifactValidation::Validated)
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
    if artifact.metadata.validation != ArtifactValidation::Validated {
        return Err(ToolError::Execution(format!(
            "'{name}' artifact is not validated"
        )));
    }
    validate_temporal_payload(
        "temporal.resolved_datetime",
        reference.schema_version,
        &artifact.value,
    )?;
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
    if artifact.metadata.validation != ArtifactValidation::Validated {
        return Err(ToolError::Execution(format!(
            "'{name}' artifact is not validated"
        )));
    }
    validate_temporal_payload(
        "temporal.resolved_date",
        reference.schema_version,
        &artifact.value,
    )?;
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
                "resolved_at": source_artifact
                    .value
                    .get("resolved_at")
                    .cloned()
                    .unwrap_or_else(|| json!(derived_at)),
                "interpretation": source_artifact
                    .value
                    .get("interpretation")
                    .cloned()
                    .unwrap_or_else(|| {
                        let kind = if source_artifact
                            .value
                            .get("original_expression")
                            .and_then(Value::as_str)
                            .is_some()
                        {
                            "parsed_expression"
                        } else {
                            "clock"
                        };
                        json!({
                            "kind": kind,
                            "timezone": source_timezone
                        })
                    }),
                "transformation": {
                    "kind": "timezone_conversion",
                    "source_timezone": source_timezone,
                    "target_timezone": target_timezone.name(),
                    "source_schema_version": parent.schema_version,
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
        )
        .await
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
        )
        .await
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
                schema_version: 2,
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
    #[test]
    fn date_artifact_schema_rejects_malformed_payloads() {
        let valid = json!({
            "date": "2026-12-04",
            "original_expression": "next Friday",
            "resolved_at": "2026-12-04T10:00:00Z",
            "interpretation": {
                "kind": "parsed_date",
                "original_expression": "next Friday"
            }
        });
        assert_eq!(
            validate_temporal_payload("temporal.resolved_date", 1, &valid).unwrap(),
            ArtifactValidation::Validated
        );

        let invalid = json!({
            "date": "2026-02-30",
            "original_expression": "30 February",
            "resolved_at": "not-a-timestamp",
            "interpretation": { "kind": "parsed_date" }
        });
        assert!(validate_temporal_payload("temporal.resolved_date", 1, &invalid).is_err());
        assert!(validate_temporal_payload("temporal.resolved_date", 2, &valid).is_err());
    }

    #[test]
    fn datetime_artifact_schema_checks_timezone_consistency() {
        let datetime = DateTime::parse_from_rfc3339("2026-01-15T12:00:00+01:00").unwrap();
        let timezone = tz("Europe/Madrid").unwrap();
        let local = datetime.with_timezone(&timezone);
        let valid = json!({
            "datetime": datetime.to_rfc3339(),
            "date": local.date_naive().to_string(),
            "timezone": "Europe/Madrid",
            "utc_offset": local.offset().to_string(),
            "abbreviation": local.format("%Z").to_string(),
            "unix_timestamp": datetime.timestamp(),
            "unix_timestamp_millis": datetime.timestamp_millis(),
            "resolved_at": "2026-01-15T11:00:00Z",
            "original_expression": "2026-01-15T12:00:00",
            "interpretation": { "kind": "parsed_expression", "timezone": "Europe/Madrid" }
        });
        assert_eq!(
            validate_temporal_payload("temporal.resolved_datetime", 2, &valid).unwrap(),
            ArtifactValidation::Validated
        );

        let mut invalid = valid.clone();
        invalid["utc_offset"] = json!("+02:00");
        assert!(validate_temporal_payload("temporal.resolved_datetime", 2, &invalid).is_err());
    }


    #[test]
    fn legacy_datetime_schema_v1_remains_readable() {
        let legacy_parse_datetime = json!({
            "datetime": "2026-01-15T12:00:00+01:00",
            "date": "2026-01-15",
            "timezone": "Europe/Madrid",
            "unix_timestamp": 1768474800_i64,
            "unix_timestamp_millis": 1768474800000_i64,
            "original_expression": "2026-01-15T12:00:00",
            "resolved_at": "2026-01-15T11:00:00Z"
        });
        assert_eq!(
            validate_temporal_payload("temporal.resolved_datetime", 1, &legacy_parse_datetime)
                .unwrap(),
            ArtifactValidation::Validated
        );

        let legacy_current_time = json!({
            "datetime": "2026-01-15T11:00:00Z",
            "timezone": "UTC",
            "unix_timestamp": 1768474800_i64,
            "unix_timestamp_millis": 1768474800000_i64
        });
        assert_eq!(
            validate_temporal_payload("temporal.resolved_datetime", 1, &legacy_current_time)
                .unwrap(),
            ArtifactValidation::Validated
        );
    }

    #[test]
    fn rejects_ambiguous_and_nonexistent_local_times() {
        let madrid = tz("Europe/Madrid").unwrap();
        assert!(instant("2026-03-29T02:30:00", madrid).is_err());
        assert!(instant("2026-10-25T02:30:00", madrid).is_err());
    }

    #[tokio::test]
    async fn date_artifacts_cannot_be_reused_across_conversations() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let mut registry = ToolRegistry::new(store);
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
        registry
            .register(
                ToolDefinition {
                    name: "get_date_info".into(),
                    description: "Get date metadata".into(),
                    parameters: json!({"type": "object"}),
                },
                GetDateInfo,
            )
            .unwrap();

        let owner_context = ToolContext {
            user_id: Some("user-1".into()),
            conversation_id: Some("conversation-a".into()),
            ..ToolContext::default()
        };
        let parsed = registry
            .execute(&owner_context, "parse_date", json!({"value": "2026-12-04"}))
            .await
            .unwrap();
        let parsed: Value = serde_json::from_str(&parsed).unwrap();

        let other_context = ToolContext {
            user_id: Some("user-1".into()),
            conversation_id: Some("conversation-b".into()),
            ..ToolContext::default()
        };
        let result = registry
            .execute(
                &other_context,
                "get_date_info",
                json!({"date": parsed["artifact"]["reference"]}),
            )
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn parsed_date_is_created_as_a_validated_date_artifact() {
        let mut registry = ToolRegistry::new(Arc::new(InMemoryArtifactStore::new()));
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
            ..ToolContext::default()
        };
        let result = registry
            .execute(&context, "parse_date", json!({"value": "2026-12-04"}))
            .await
            .unwrap();
        let result: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            result["artifact"]["reference"]["type_id"],
            "temporal.resolved_date"
        );
        assert_eq!(result["artifact"]["validation"], "validated");
    }

    #[tokio::test]
    async fn date_only_operations_reject_datetime_artifacts() {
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
                    name: "get_date_info".into(),
                    description: "Get date metadata".into(),
                    parameters: json!({"type": "object"}),
                },
                GetDateInfo,
            )
            .unwrap();
        let context = ToolContext {
            user_id: Some("user-1".into()),
            conversation_id: Some("conversation-1".into()),
            ..ToolContext::default()
        };
        let parsed = registry
            .execute(
                &context,
                "parse_datetime",
                json!({"value": "2026-12-04T10:00:00Z"}),
            )
            .await
            .unwrap();
        let parsed: Value = serde_json::from_str(&parsed).unwrap();
        let result = registry
            .execute(
                &context,
                "get_date_info",
                json!({"date": parsed["artifact"]["reference"]}),
            )
            .await;
        assert!(result.is_err());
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
