//! Canonical validation for temporal artifact payloads consumed across tools.

use chrono::{DateTime, NaiveDate};
use chrono_tz::Tz;
use serde_json::Value;

pub const TEMPORAL_UNKNOWN_SENTINEL: &str = "unknown";

fn required_string<'a>(value: &'a Value, type_id: &str, name: &str) -> Result<&'a str, String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|field| !field.is_empty())
        .ok_or_else(|| format!("'{type_id}' payload requires non-empty '{name}'"))
}

fn validate_original_expression(value: &Value, type_id: &str) -> Result<(), String> {
    let original = required_string(value, type_id, "original_expression")?;
    let interpretation_original = value
        .pointer("/interpretation/original_expression")
        .and_then(Value::as_str)
        .filter(|field| !field.is_empty())
        .ok_or_else(|| {
            format!("'{type_id}' payload requires non-empty 'interpretation.original_expression'")
        })?;
    if interpretation_original != original {
        return Err(format!(
            "'{type_id}' interpretation.original_expression must match original_expression"
        ));
    }
    Ok(())
}

/// Validate the complete schema-v1 payload for date and datetime references.
///
/// This lives in the artifact domain crate so every consumer applies the same
/// contract instead of trusting the producer's validation marker.
pub fn validate_temporal_reference(
    type_id: &str,
    schema_version: u32,
    value: &Value,
) -> Result<(), String> {
    if schema_version != 1 {
        return Err(format!(
            "unsupported schema version {schema_version} for '{type_id}'"
        ));
    }

    match type_id {
        "temporal.resolved_date" => {
            NaiveDate::parse_from_str(required_string(value, type_id, "date")?, "%Y-%m-%d")
                .map_err(|error| format!("invalid resolved date: {error}"))?;
            validate_original_expression(value, type_id)?;
            DateTime::parse_from_rfc3339(required_string(value, type_id, "resolved_at")?)
                .map_err(|error| format!("invalid resolved_at: {error}"))?;
            if value
                .pointer("/interpretation/kind")
                .and_then(Value::as_str)
                != Some("parsed_date")
            {
                return Err(
                    "temporal.resolved_date requires interpretation.kind='parsed_date'".into(),
                );
            }
        }
        "temporal.resolved_datetime" => {
            let datetime =
                DateTime::parse_from_rfc3339(required_string(value, type_id, "datetime")?)
                    .map_err(|error| format!("invalid datetime: {error}"))?;
            let timezone = required_string(value, type_id, "timezone")?;
            let (date, offset, abbreviation) = if timezone == TEMPORAL_UNKNOWN_SENTINEL {
                (
                    datetime.date_naive().to_string(),
                    datetime.format("%:z").to_string(),
                    TEMPORAL_UNKNOWN_SENTINEL.to_owned(),
                )
            } else {
                let zone: Tz = timezone
                    .parse()
                    .map_err(|_| format!("unknown IANA timezone '{timezone}'"))?;
                let local = datetime.with_timezone(&zone);
                (
                    local.date_naive().to_string(),
                    local.format("%:z").to_string(),
                    local.format("%Z").to_string(),
                )
            };
            if required_string(value, type_id, "date")? != date
                || required_string(value, type_id, "utc_offset")? != offset
                || required_string(value, type_id, "abbreviation")? != abbreviation
                || value.get("unix_timestamp").and_then(Value::as_i64) != Some(datetime.timestamp())
                || value.get("unix_timestamp_millis").and_then(Value::as_i64)
                    != Some(datetime.timestamp_millis())
            {
                return Err("temporal.resolved_datetime derived fields are inconsistent".into());
            }
            let resolved_at = required_string(value, type_id, "resolved_at")?;
            if resolved_at != TEMPORAL_UNKNOWN_SENTINEL {
                DateTime::parse_from_rfc3339(resolved_at)
                    .map_err(|error| format!("invalid resolved_at: {error}"))?;
            }
            validate_original_expression(value, type_id)?;
            let kind = value
                .pointer("/interpretation/kind")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    "temporal.resolved_datetime requires interpretation.kind".to_owned()
                })?;
            if !matches!(
                kind,
                "clock" | "parsed_expression" | TEMPORAL_UNKNOWN_SENTINEL
            ) {
                return Err(format!("unsupported interpretation.kind '{kind}'"));
            }
            let interpretation_timezone = value
                .pointer("/interpretation/timezone")
                .and_then(Value::as_str)
                .filter(|field| !field.is_empty())
                .ok_or_else(|| {
                    "temporal.resolved_datetime requires interpretation.timezone".to_owned()
                })?;
            if interpretation_timezone != TEMPORAL_UNKNOWN_SENTINEL {
                let _: Tz = interpretation_timezone.parse().map_err(|_| {
                    format!("unknown interpretation timezone '{interpretation_timezone}'")
                })?;
            }
        }
        _ => {
            return Err(format!(
                "'{type_id}' is not a supported temporal reference type"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_complete_datetime_contract() {
        let value = json!({
            "datetime": "2026-12-05T12:00:00+01:00",
            "date": "2026-12-05",
            "timezone": "Europe/Madrid",
            "utc_offset": "+01:00",
            "abbreviation": "CET",
            "unix_timestamp": 1796468400_i64,
            "unix_timestamp_millis": 1796468400000_i64,
            "original_expression": "today at noon",
            "resolved_at": "2026-12-05T11:00:00Z",
            "interpretation": {
                "kind": "parsed_expression",
                "timezone": "Europe/Madrid",
                "original_expression": "today at noon"
            }
        });

        assert!(validate_temporal_reference("temporal.resolved_datetime", 1, &value).is_ok());
    }

    #[test]
    fn requires_nested_original_expression_to_match_for_dates_and_datetimes() {
        let date = json!({
            "date": "2026-12-05",
            "original_expression": "next Friday",
            "resolved_at": "2026-12-05T11:00:00Z",
            "interpretation": {
                "kind": "parsed_date",
                "original_expression": "next Friday"
            }
        });
        assert!(validate_temporal_reference("temporal.resolved_date", 1, &date).is_ok());

        let mut missing_date = date.clone();
        missing_date["interpretation"]
            .as_object_mut()
            .unwrap()
            .remove("original_expression");
        assert!(validate_temporal_reference("temporal.resolved_date", 1, &missing_date).is_err());

        let mut mismatched_date = date.clone();
        mismatched_date["interpretation"]["original_expression"] = json!("tomorrow");
        assert!(
            validate_temporal_reference("temporal.resolved_date", 1, &mismatched_date).is_err()
        );

        let datetime = json!({
            "datetime": "2026-12-05T12:00:00+01:00",
            "date": "2026-12-05",
            "timezone": "Europe/Madrid",
            "utc_offset": "+01:00",
            "abbreviation": "CET",
            "unix_timestamp": 1796468400_i64,
            "unix_timestamp_millis": 1796468400000_i64,
            "original_expression": "today at noon",
            "resolved_at": "2026-12-05T11:00:00Z",
            "interpretation": {
                "kind": "parsed_expression",
                "timezone": "Europe/Madrid",
                "original_expression": "today at noon"
            }
        });
        assert!(validate_temporal_reference("temporal.resolved_datetime", 1, &datetime).is_ok());

        let mut missing_datetime = datetime.clone();
        missing_datetime["interpretation"]
            .as_object_mut()
            .unwrap()
            .remove("original_expression");
        assert!(
            validate_temporal_reference("temporal.resolved_datetime", 1, &missing_datetime)
                .is_err()
        );

        let mut mismatched_datetime = datetime;
        mismatched_datetime["interpretation"]["original_expression"] = json!("tomorrow at noon");
        assert!(
            validate_temporal_reference("temporal.resolved_datetime", 1, &mismatched_datetime)
                .is_err()
        );
    }

    #[test]
    fn rejects_incomplete_and_unsupported_temporal_references() {
        let incomplete = json!({"datetime": "2026-12-05T12:00:00Z"});
        let result = validate_temporal_reference("temporal.resolved_datetime", 1, &incomplete);
        assert!(result.is_err());
        assert!(validate_temporal_reference("temporal.resolved_date", 2, &json!({})).is_err());
    }
}
