//! SQLite-backed durable implementation of the runtime artifact store.

use std::{path::Path, sync::Arc};

use agent_artifacts::{
    Artifact, ArtifactAccessContext, ArtifactDescriptor, ArtifactError, ArtifactId,
    ArtifactMetadata, ArtifactPage, ArtifactPageQuery, ArtifactRef, ArtifactScope, ArtifactStore,
    ArtifactValidation, DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES, NewArtifact, TEMPORAL_UNKNOWN_SENTINEL,
};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use chrono_tz::Tz;
use rusqlite::{Connection, OptionalExtension, params};
use tokio::sync::Mutex;
#[derive(Clone)]
pub struct SqliteArtifactStore {
    connection: Arc<Mutex<Connection>>,
    max_payload_bytes: usize,
}

impl SqliteArtifactStore {
    /// Configure the maximum serialized artifact payload size accepted by this store.
    pub fn with_max_payload_bytes(mut self, max_payload_bytes: usize) -> Self {
        self.max_payload_bytes = max_payload_bytes;
        self
    }

    /// Delete artifacts in one exact owner/scope pair. This is intended for
    /// trusted lifecycle code after the owning conversation or run is removed.
    pub async fn delete_scope(
        &self,
        owner_id: &str,
        scope: &ArtifactScope,
    ) -> Result<usize, ArtifactError> {
        if owner_id.trim().is_empty() {
            return Err(ArtifactError::InvalidMetadata(
                "owner_id must not be empty".into(),
            ));
        }
        let (kind, id) = scope_parts(scope);
        let mut connection = self.connection.lock().await;
        let transaction = connection
            .transaction()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        transaction
            .execute(
                "DELETE FROM artifact_delegations WHERE owner_id = ?1 AND artifact_id IN
             (SELECT id FROM artifacts WHERE owner_id = ?1 AND scope_kind = ?2 AND scope_id = ?3)",
                params![owner_id, kind, id],
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        if let ArtifactScope::Conversation { conversation_id } = scope {
            transaction.execute(
                "DELETE FROM artifact_delegations WHERE owner_id = ?1 AND recipient_conversation_id = ?2",
                params![owner_id, conversation_id],
            ).map_err(|_| ArtifactError::StoreUnavailable)?;
        }
        let deleted = transaction
            .execute(
                "DELETE FROM artifacts WHERE owner_id = ?1 AND scope_kind = ?2 AND scope_id = ?3",
                params![owner_id, kind, id],
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        transaction
            .commit()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        tracing::info!(
            audit_event = "artifact_deleted",
            scope_kind = kind,
            deleted_count = deleted,
            "artifact scope cleanup completed"
        );
        Ok(deleted)
    }

    /// Permanently remove every artifact owned by a deleted user account.
    ///
    /// This operation is reserved for trusted account-lifecycle code; owner IDs
    /// must come from the authenticated identity store, never from model input.
    pub async fn delete_owner(&self, owner_id: &str) -> Result<usize, ArtifactError> {
        if owner_id.trim().is_empty() {
            return Err(ArtifactError::InvalidMetadata(
                "owner_id must not be empty".into(),
            ));
        }
        let mut connection = self.connection.lock().await;
        let transaction = connection
            .transaction()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        transaction
            .execute(
                "DELETE FROM artifact_delegations WHERE owner_id = ?1",
                [owner_id],
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let deleted = transaction
            .execute("DELETE FROM artifacts WHERE owner_id = ?1", [owner_id])
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        transaction
            .commit()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        tracing::info!(
            audit_event = "artifact_owner_deleted",
            deleted_count = deleted,
            "artifacts removed for deleted owner"
        );
        Ok(deleted)
    }

    /// Permanently remove all artifacts whose explicit expiry deadline has passed.
    pub async fn prune_expired(&self, now: DateTime<Utc>) -> Result<usize, ArtifactError> {
        let mut connection = self.connection.lock().await;
        let transaction = connection
            .transaction()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let now_text = now.to_rfc3339_opts(SecondsFormat::Nanos, true);
        transaction.execute(
            "DELETE FROM artifact_delegations
             WHERE (expires_at IS NOT NULL AND expires_at <= ?1)
                OR artifact_id IN (SELECT id FROM artifacts WHERE expires_at IS NOT NULL AND expires_at <= ?1)",
            [&now_text],
        ).map_err(|_| ArtifactError::StoreUnavailable)?;
        let deleted = transaction
            .execute(
                "DELETE FROM artifacts WHERE expires_at IS NOT NULL AND expires_at <= ?1",
                [&now_text],
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        transaction
            .commit()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        tracing::info!(
            audit_event = "artifact_expired",
            deleted_count = deleted,
            "expired artifacts pruned"
        );
        Ok(deleted)
    }

    /// Load artifacts created in one run, including one-shot runs without a
    /// persisted conversation transcript. The access context must be supplied
    /// by the trusted host and must identify the principal and run.
    pub async fn list_created_by_run(
        &self,
        access: &ArtifactAccessContext,
    ) -> Result<Vec<Artifact>, ArtifactError> {
        let run_id = access.run_id.ok_or(ArtifactError::InvalidScope)?;
        if access.principal_id.trim().is_empty() {
            return Err(ArtifactError::InvalidMetadata(
                "principal_id must not be empty".into(),
            ));
        }
        let connection = self.connection.lock().await;
        let mut statement = connection
            .prepare(
                "SELECT artifact_json, expires_at FROM artifacts
                 WHERE owner_id = ?1
                   AND json_extract(artifact_json, '$.metadata.provenance.run_id') = ?2
                 ORDER BY created_at ASC
                 LIMIT 16",
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let rows = statement
            .query_map(params![access.principal_id, run_id.to_string()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let mut artifacts = Vec::new();
        for row in rows {
            let (json, expires_at) = row.map_err(|_| ArtifactError::StoreUnavailable)?;
            if expires_at
                .as_deref()
                .map(parse_expiry)
                .transpose()?
                .is_some_and(|expires_at| expires_at <= Utc::now())
            {
                continue;
            }
            let artifact: Artifact =
                serde_json::from_str(&json).map_err(|_| ArtifactError::StoreUnavailable)?;
            // The run ID comes from trusted provenance, never model input.
            // This intentionally includes conversation-scoped artifacts created
            // by a temporary one-shot conversation that has since been deleted.
            if artifact.metadata.owner_id != access.principal_id {
                return Err(ArtifactError::AccessDenied);
            }
            if artifact.metadata.provenance.run_id == Some(run_id)
                && artifact.metadata.validation == ArtifactValidation::Validated
            {
                artifacts.push(artifact);
            }
            if artifacts.len() == 16 {
                break;
            }
        }
        Ok(artifacts)
    }

    /// Open or create an artifact database at the supplied path.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ArtifactError> {
        let mut connection = Connection::open(path).map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch("PRAGMA journal_mode = WAL;")
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch(include_str!("../migrations/0012_artifacts.sql"))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let has_expires_at = {
            let mut statement = connection
                .prepare("PRAGMA table_info(artifacts)")
                .map_err(|_| ArtifactError::StoreUnavailable)?;
            let columns = statement
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|_| ArtifactError::StoreUnavailable)?;
            columns
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| ArtifactError::StoreUnavailable)?
                .iter()
                .any(|name| name == "expires_at")
        };
        if !has_expires_at {
            connection
                .execute_batch(include_str!("../migrations/0013_artifact_expiration.sql"))
                .map_err(|_| ArtifactError::StoreUnavailable)?;
        }
        migrate_temporal_datetime_artifacts(&mut connection)?;
        connection
            .execute_batch(include_str!("../migrations/0016_artifact_delegations.sql"))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch(include_str!(
                "../migrations/0017_artifact_discovery_index.sql"
            ))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        migrate_artifact_discovery_timestamps(&mut connection)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            max_payload_bytes: DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES,
        })
    }

    /// Create an isolated in-memory SQLite artifact store.
    pub fn open_in_memory() -> Result<Self, ArtifactError> {
        let mut connection =
            Connection::open_in_memory().map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch(include_str!("../migrations/0012_artifacts.sql"))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch(include_str!("../migrations/0013_artifact_expiration.sql"))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        migrate_temporal_datetime_artifacts(&mut connection)?;
        connection
            .execute_batch(include_str!("../migrations/0016_artifact_delegations.sql"))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch(include_str!(
                "../migrations/0017_artifact_discovery_index.sql"
            ))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        migrate_artifact_discovery_timestamps(&mut connection)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            max_payload_bytes: DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES,
        })
    }
}

/// Backfill the strict datetime payload contract without changing artifact
/// identity, revision, schema version, descriptors, or references.
///
/// The migration is recorded transactionally and is safe to run on every open.
fn migrate_temporal_datetime_artifacts(
    connection: &mut Connection,
) -> Result<usize, ArtifactError> {
    connection
        .execute_batch(include_str!(
            "../migrations/0015_temporal_datetime_metadata.sql"
        ))
        .map_err(|_| ArtifactError::StoreUnavailable)?;

    let transaction = connection
        .transaction()
        .map_err(|_| ArtifactError::StoreUnavailable)?;
    let already_applied: bool = transaction
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM artifact_migrations WHERE migration_id = ?1)",
            ["0015_temporal_datetime_metadata"],
            |row| row.get(0),
        )
        .map_err(|_| ArtifactError::StoreUnavailable)?;
    if already_applied {
        return Ok(0);
    }

    let legacy_rows = {
        let mut statement = transaction
            .prepare(
                "SELECT id, artifact_json FROM artifacts
                 WHERE type_id = 'temporal.resolved_datetime' AND schema_version = 1",
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArtifactError::StoreUnavailable)?
    };

    let mut migrated = 0;
    for (id, serialized) in legacy_rows {
        let mut artifact: serde_json::Value =
            serde_json::from_str(&serialized).map_err(|_| ArtifactError::StoreUnavailable)?;
        let value = artifact
            .get_mut("value")
            .and_then(serde_json::Value::as_object_mut)
            .ok_or(ArtifactError::StoreUnavailable)?;

        let datetime_text = value
            .get("datetime")
            .and_then(serde_json::Value::as_str)
            .ok_or(ArtifactError::StoreUnavailable)?;
        let datetime = DateTime::parse_from_rfc3339(datetime_text)
            .map_err(|_| ArtifactError::StoreUnavailable)?;

        let timezone_name = value
            .get("timezone")
            .and_then(serde_json::Value::as_str)
            .filter(|timezone| !timezone.is_empty())
            .or_else(|| {
                value
                    .get("transformation")
                    .and_then(|transformation| transformation.get("target_timezone"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|timezone| !timezone.is_empty())
            })
            .or_else(|| {
                value
                    .get("interpretation")
                    .and_then(|interpretation| interpretation.get("timezone"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|timezone| !timezone.is_empty())
            });
        let timezone = match timezone_name {
            Some(name) if name == TEMPORAL_UNKNOWN_SENTINEL => TEMPORAL_UNKNOWN_SENTINEL.to_owned(),
            Some(name) => {
                let _: Tz = name.parse().map_err(|_| ArtifactError::StoreUnavailable)?;
                name.to_owned()
            }
            None => TEMPORAL_UNKNOWN_SENTINEL.to_owned(),
        };

        let (date, utc_offset, abbreviation) = if timezone == TEMPORAL_UNKNOWN_SENTINEL {
            (
                datetime.date_naive().to_string(),
                datetime.format("%:z").to_string(),
                TEMPORAL_UNKNOWN_SENTINEL.to_owned(),
            )
        } else {
            let zone: Tz = timezone
                .parse()
                .map_err(|_| ArtifactError::StoreUnavailable)?;
            let local = datetime.with_timezone(&zone);
            (
                local.date_naive().to_string(),
                local.format("%:z").to_string(),
                local.format("%Z").to_string(),
            )
        };

        let original_expression = value
            .get("original_expression")
            .and_then(serde_json::Value::as_str)
            .filter(|expression| !expression.trim().is_empty())
            .or_else(|| {
                value
                    .get("interpretation")
                    .and_then(|interpretation| interpretation.get("original_expression"))
                    .and_then(serde_json::Value::as_str)
                    .filter(|expression| !expression.trim().is_empty())
            })
            .unwrap_or(TEMPORAL_UNKNOWN_SENTINEL)
            .to_owned();
        let resolved_at = value
            .get("resolved_at")
            .and_then(serde_json::Value::as_str)
            .filter(|timestamp| DateTime::parse_from_rfc3339(timestamp).is_ok())
            .unwrap_or(TEMPORAL_UNKNOWN_SENTINEL)
            .to_owned();

        value.insert("date".into(), serde_json::json!(date));
        value.insert("timezone".into(), serde_json::json!(timezone));
        value.insert("utc_offset".into(), serde_json::json!(utc_offset));
        value.insert("abbreviation".into(), serde_json::json!(abbreviation));
        value.insert(
            "unix_timestamp".into(),
            serde_json::json!(datetime.timestamp()),
        );
        value.insert(
            "unix_timestamp_millis".into(),
            serde_json::json!(datetime.timestamp_millis()),
        );
        value.insert(
            "original_expression".into(),
            serde_json::json!(original_expression),
        );
        value.insert("resolved_at".into(), serde_json::json!(resolved_at));

        let fallback_interpretation_timezone = value
            .get("transformation")
            .and_then(|transformation| transformation.get("source_timezone"))
            .and_then(serde_json::Value::as_str)
            .filter(|timezone| {
                *timezone == TEMPORAL_UNKNOWN_SENTINEL || timezone.parse::<Tz>().is_ok()
            })
            .or_else(|| {
                value
                    .get("timezone")
                    .and_then(serde_json::Value::as_str)
                    .filter(|timezone| {
                        *timezone == TEMPORAL_UNKNOWN_SENTINEL || timezone.parse::<Tz>().is_ok()
                    })
            })
            .unwrap_or(TEMPORAL_UNKNOWN_SENTINEL)
            .to_owned();

        let interpretation = value
            .entry("interpretation")
            .or_insert_with(|| serde_json::json!({}));
        if !interpretation.is_object() {
            *interpretation = serde_json::json!({});
        }
        let interpretation = interpretation
            .as_object_mut()
            .ok_or(ArtifactError::StoreUnavailable)?;
        let kind = interpretation
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .filter(|kind| matches!(*kind, "clock" | "parsed_expression"))
            .unwrap_or(TEMPORAL_UNKNOWN_SENTINEL)
            .to_owned();
        let interpretation_timezone = interpretation
            .get("timezone")
            .and_then(serde_json::Value::as_str)
            .filter(|timezone| {
                *timezone == TEMPORAL_UNKNOWN_SENTINEL || timezone.parse::<Tz>().is_ok()
            })
            .unwrap_or(&fallback_interpretation_timezone)
            .to_owned();
        interpretation.insert("kind".into(), serde_json::json!(kind));
        interpretation.insert(
            "timezone".into(),
            serde_json::json!(interpretation_timezone),
        );

        let migrated_json =
            serde_json::to_string(&artifact).map_err(|_| ArtifactError::StoreUnavailable)?;
        transaction
            .execute(
                "UPDATE artifacts SET artifact_json = ?1 WHERE id = ?2",
                params![migrated_json, id],
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        migrated += 1;
    }

    transaction
        .execute(
            "INSERT INTO artifact_migrations (migration_id, applied_at) VALUES (?1, ?2)",
            params!["0015_temporal_datetime_metadata", Utc::now().to_rfc3339()],
        )
        .map_err(|_| ArtifactError::StoreUnavailable)?;
    transaction
        .commit()
        .map_err(|_| ArtifactError::StoreUnavailable)?;
    tracing::info!(
        audit_event = "artifact_migration_completed",
        migration_id = "0015_temporal_datetime_metadata",
        migrated_count = migrated,
        "legacy datetime artifacts migrated"
    );
    Ok(migrated)
}

fn migrate_artifact_discovery_timestamps(connection: &mut Connection) -> Result<(), ArtifactError> {
    let applied = connection
        .query_row(
            "SELECT 1 FROM artifact_migrations WHERE migration_id = ?1",
            ["0017_artifact_discovery_index"],
            |_| Ok(()),
        )
        .optional()
        .map_err(|_| ArtifactError::StoreUnavailable)?
        .is_some();
    if applied {
        return Ok(());
    }

    let transaction = connection
        .transaction()
        .map_err(|_| ArtifactError::StoreUnavailable)?;
    let rows = {
        let mut statement = transaction
            .prepare("SELECT id, created_at, expires_at FROM artifacts")
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArtifactError::StoreUnavailable)?
    };
    for (id, created_at, expires_at) in rows {
        let normalized_created_at = DateTime::parse_from_rfc3339(&created_at)
            .map_err(|_| ArtifactError::StoreUnavailable)?
            .with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Nanos, true);
        let normalized_expiry = expires_at
            .as_deref()
            .map(parse_expiry)
            .transpose()?
            .map(|value| value.to_rfc3339_opts(SecondsFormat::Nanos, true));
        transaction
            .execute(
                "UPDATE artifacts SET created_at = ?1, expires_at = ?2 WHERE id = ?3",
                params![normalized_created_at, normalized_expiry, id],
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
    }
    transaction
        .execute(
            "INSERT INTO artifact_migrations (migration_id, applied_at) VALUES (?1, ?2)",
            params!["0017_artifact_discovery_index", Utc::now().to_rfc3339()],
        )
        .map_err(|_| ArtifactError::StoreUnavailable)?;
    transaction
        .commit()
        .map_err(|_| ArtifactError::StoreUnavailable)?;
    Ok(())
}

fn scope_parts(scope: &ArtifactScope) -> (&'static str, String) {
    match scope {
        ArtifactScope::Run { run_id } => ("run", run_id.to_string()),
        ArtifactScope::Conversation { conversation_id } => {
            ("conversation", conversation_id.clone())
        }
    }
}

fn scope_is_authorized(access: &ArtifactAccessContext, kind: &str, id: &str) -> bool {
    match kind {
        "run" => access.run_id.is_some_and(|run_id| run_id.to_string() == id),
        "conversation" => access.conversation_id.as_deref() == Some(id),
        _ => false,
    }
}

fn validate_new_artifact(
    access: &ArtifactAccessContext,
    artifact: &NewArtifact,
) -> Result<(), ArtifactError> {
    if access.principal_id.trim().is_empty()
        || artifact.type_id.trim().is_empty()
        || artifact.schema_version == 0
        || artifact.description.trim().is_empty()
    {
        return Err(ArtifactError::InvalidMetadata(
            "principal, type, schema version and description must be valid".into(),
        ));
    }
    let (kind, id) = scope_parts(&artifact.scope);
    if id.trim().is_empty() || !scope_is_authorized(access, kind, &id) {
        return Err(ArtifactError::InvalidScope);
    }
    Ok(())
}

fn validate_reference_identity(
    artifact: &Artifact,
    reference: &ArtifactRef,
) -> Result<(), ArtifactError> {
    if reference.type_id != artifact.metadata.type_id {
        return Err(ArtifactError::TypeMismatch);
    }
    if reference.schema_version != artifact.metadata.schema_version {
        return Err(ArtifactError::SchemaVersionMismatch);
    }
    if reference.revision != artifact.metadata.revision {
        return Err(ArtifactError::RevisionMismatch);
    }
    Ok(())
}

fn validate_reference(
    access: &ArtifactAccessContext,
    artifact: &Artifact,
    reference: &ArtifactRef,
) -> Result<(), ArtifactError> {
    if artifact.metadata.owner_id != access.principal_id {
        return Err(ArtifactError::AccessDenied);
    }
    let (kind, id) = scope_parts(&artifact.metadata.scope);
    if !scope_is_authorized(access, kind, &id) {
        return Err(ArtifactError::InvalidScope);
    }
    validate_reference_identity(artifact, reference)
}

fn parse_expiry(value: &str) -> Result<DateTime<Utc>, ArtifactError> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| ArtifactError::StoreUnavailable)
}

#[async_trait]
impl ArtifactStore for SqliteArtifactStore {
    async fn list_scope(
        &self,
        access: &ArtifactAccessContext,
        scope: &ArtifactScope,
        query: &ArtifactPageQuery,
    ) -> Result<ArtifactPage, ArtifactError> {
        if access.principal_id.trim().is_empty() {
            return Err(ArtifactError::InvalidMetadata(
                "principal_id must not be empty".into(),
            ));
        }
        let (kind, id) = scope_parts(scope);
        if id.trim().is_empty() || !scope_is_authorized(access, kind, &id) {
            return Err(ArtifactError::InvalidScope);
        }
        query.validate()?;
        let cursor_created_at = query.after.as_ref().map(|position| {
            position
                .created_at
                .to_rfc3339_opts(SecondsFormat::Nanos, true)
        });
        let cursor_id = query
            .after
            .as_ref()
            .map(|position| position.artifact_id.to_string());
        let created_after = query
            .created_after
            .as_ref()
            .map(|value| value.to_rfc3339_opts(SecondsFormat::Nanos, true));
        let created_before = query
            .created_before
            .as_ref()
            .map(|value| value.to_rfc3339_opts(SecondsFormat::Nanos, true));
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true);

        let connection = self.connection.lock().await;
        let mut statement = connection
            .prepare(
                "SELECT descriptor_json FROM artifacts
             WHERE owner_id = ?1
               AND (
                    (scope_kind = ?2 AND scope_id = ?3)
                    OR (
                        ?2 = 'conversation'
                        AND EXISTS (
                            SELECT 1 FROM artifact_delegations g
                            WHERE g.owner_id = ?1
                              AND g.artifact_id = artifacts.id
                              AND g.recipient_conversation_id = ?3
                              AND (g.expires_at IS NULL OR g.expires_at > ?4)
                        )
                    )
               )
               AND (expires_at IS NULL OR expires_at > ?4)
               AND (?5 IS NULL OR type_id = ?5)
               AND (?6 IS NULL OR created_at >= ?6)
               AND (?7 IS NULL OR created_at < ?7)
               AND (?8 IS NULL OR created_at < ?8 OR (created_at = ?8 AND id < ?9))
             ORDER BY created_at DESC, id DESC
             LIMIT ?10",
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let rows = statement
            .query_map(
                params![
                    access.principal_id,
                    kind,
                    id,
                    now,
                    query.type_id,
                    created_after,
                    created_before,
                    cursor_created_at,
                    cursor_id,
                    (query.limit + 1) as i64,
                ],
                |row| row.get::<_, String>(0),
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let mut descriptors = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let has_more = descriptors.len() > query.limit;
        descriptors.truncate(query.limit);
        let artifacts = descriptors
            .into_iter()
            .map(|json| serde_json::from_str(&json).map_err(|_| ArtifactError::StoreUnavailable))
            .collect::<Result<Vec<ArtifactDescriptor>, ArtifactError>>()?;
        Ok(ArtifactPage {
            artifacts,
            has_more,
        })
    }

    async fn create(
        &self,
        access: &ArtifactAccessContext,
        new_artifact: NewArtifact,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        validate_new_artifact(access, &new_artifact)?;
        let id = ArtifactId::new();
        let artifact = Artifact {
            id,
            metadata: ArtifactMetadata {
                type_id: new_artifact.type_id,
                schema_version: new_artifact.schema_version,
                revision: 1,
                description: new_artifact.description,
                owner_id: access.principal_id.clone(),
                scope: new_artifact.scope,
                provenance: new_artifact.provenance,
                validation: new_artifact.validation,
                created_at: Utc::now(),
                expires_at: new_artifact.expires_at,
            },
            value: new_artifact.value,
        };
        let descriptor = artifact.descriptor();
        let (scope_kind, scope_id) = scope_parts(&artifact.metadata.scope);
        let payload_bytes = serde_json::to_vec(&artifact.value)
            .map_err(|_| ArtifactError::StoreUnavailable)?
            .len();
        if payload_bytes > self.max_payload_bytes {
            return Err(ArtifactError::PayloadTooLarge {
                max_bytes: self.max_payload_bytes,
                actual_bytes: payload_bytes,
            });
        }
        let artifact_json =
            serde_json::to_string(&artifact).map_err(|_| ArtifactError::StoreUnavailable)?;
        let descriptor_json =
            serde_json::to_string(&descriptor).map_err(|_| ArtifactError::StoreUnavailable)?;
        let connection = self.connection.lock().await;
        connection
            .execute(
                "INSERT INTO artifacts (id, owner_id, scope_kind, scope_id, type_id, schema_version, revision, created_at, descriptor_json, artifact_json, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    artifact.id.to_string(),
                    artifact.metadata.owner_id,
                    scope_kind,
                    scope_id,
                    artifact.metadata.type_id,
                    artifact.metadata.schema_version as i64,
                    artifact.metadata.revision as i64,
                    artifact.metadata.created_at.to_rfc3339_opts(SecondsFormat::Nanos, true),
                    descriptor_json,
                    artifact_json,
                    artifact.metadata.expires_at.map(|value| value.to_rfc3339_opts(SecondsFormat::Nanos, true))
                ],
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        tracing::info!(
            audit_event = "artifact_created",
            artifact_id = %artifact.id,
            artifact_type = %artifact.metadata.type_id,
            payload_bytes,
            "artifact created"
        );
        Ok(descriptor)
    }

    async fn get(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<Artifact, ArtifactError> {
        let connection = self.connection.lock().await;
        let row: Option<(String, Option<String>)> = connection
            .query_row(
                "SELECT artifact_json, expires_at FROM artifacts WHERE id = ?1",
                [reference.id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let (json, expires_at) = row.ok_or(ArtifactError::NotFound)?;
        let artifact: Artifact =
            serde_json::from_str(&json).map_err(|_| ArtifactError::StoreUnavailable)?;
        if let Err(error) = validate_reference(access, &artifact, reference) {
            tracing::warn!(
                audit_event = "artifact_access_denied",
                artifact_id = %reference.id,
                artifact_type = %reference.type_id,
                error = %error,
                "artifact resolution denied"
            );
            return Err(error);
        }
        if expires_at
            .as_deref()
            .map(parse_expiry)
            .transpose()?
            .is_some_and(|expires_at| expires_at <= Utc::now())
        {
            tracing::warn!(
                audit_event = "artifact_expired",
                artifact_id = %reference.id,
                artifact_type = %reference.type_id,
                "expired artifact resolution rejected"
            );
            return Err(ArtifactError::Expired);
        }
        tracing::info!(
            audit_event = "artifact_resolved",
            artifact_id = %reference.id,
            artifact_type = %reference.type_id,
            "artifact resolved"
        );
        Ok(artifact)
    }

    async fn describe(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        let connection = self.connection.lock().await;
        let row: Option<(String, String, String, String, i64, i64, String, Option<String>)> = connection
            .query_row(
                "SELECT owner_id, scope_kind, scope_id, type_id, schema_version, revision, descriptor_json, expires_at FROM artifacts WHERE id = ?1",
                [reference.id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?)),
            )
            .optional()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let (
            owner,
            scope_kind,
            scope_id,
            type_id,
            schema_version,
            revision,
            descriptor_json,
            expires_at,
        ) = row.ok_or(ArtifactError::NotFound)?;
        if owner != access.principal_id {
            tracing::warn!(
                audit_event = "artifact_access_denied",
                artifact_id = %reference.id,
                artifact_type = %reference.type_id,
                "artifact descriptor access denied"
            );
            return Err(ArtifactError::AccessDenied);
        }
        if !scope_is_authorized(access, &scope_kind, &scope_id) {
            return Err(ArtifactError::InvalidScope);
        }
        if reference.type_id != type_id {
            return Err(ArtifactError::TypeMismatch);
        }
        if reference.schema_version != schema_version as u32 {
            return Err(ArtifactError::SchemaVersionMismatch);
        }
        if reference.revision != revision as u64 {
            return Err(ArtifactError::RevisionMismatch);
        }
        if expires_at
            .as_deref()
            .map(parse_expiry)
            .transpose()?
            .is_some_and(|expires_at| expires_at <= Utc::now())
        {
            return Err(ArtifactError::Expired);
        }
        let descriptor =
            serde_json::from_str(&descriptor_json).map_err(|_| ArtifactError::StoreUnavailable)?;
        tracing::info!(
            audit_event = "artifact_described",
            artifact_id = %reference.id,
            artifact_type = %reference.type_id,
            "artifact descriptor resolved"
        );
        Ok(descriptor)
    }

    async fn grant(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        let conversation_id = access
            .conversation_id
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .ok_or(ArtifactError::InvalidScope)?;
        if access.principal_id.trim().is_empty() {
            return Err(ArtifactError::InvalidMetadata(
                "principal_id must not be empty".into(),
            ));
        }
        let connection = self.connection.lock().await;
        let row: Option<(String, Option<String>)> = connection
            .query_row(
                "SELECT artifact_json, expires_at FROM artifacts WHERE id = ?1",
                [reference.id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let (json, expires_at) = row.ok_or(ArtifactError::NotFound)?;
        let artifact: Artifact =
            serde_json::from_str(&json).map_err(|_| ArtifactError::StoreUnavailable)?;
        if artifact.metadata.owner_id != access.principal_id {
            return Err(ArtifactError::AccessDenied);
        }
        validate_reference_identity(&artifact, reference)?;
        if expires_at
            .as_deref()
            .map(parse_expiry)
            .transpose()?
            .is_some_and(|expiry| expiry <= Utc::now())
        {
            return Err(ArtifactError::Expired);
        }
        let descriptor = artifact.descriptor();
        connection.execute(
            "INSERT INTO artifact_delegations (owner_id, artifact_id, recipient_conversation_id, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(owner_id, artifact_id, recipient_conversation_id) DO UPDATE SET expires_at = excluded.expires_at",
            params![access.principal_id, reference.id.to_string(), conversation_id, Utc::now().to_rfc3339(), expires_at],
        ).map_err(|_| ArtifactError::StoreUnavailable)?;
        tracing::info!(audit_event = "artifact_delegated", artifact_id = %reference.id, recipient_conversation_id = %conversation_id, "artifact read access delegated to conversation");
        Ok(descriptor)
    }

    async fn get_delegated(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<Artifact, ArtifactError> {
        let conversation_id = access
            .conversation_id
            .as_deref()
            .ok_or(ArtifactError::NotFound)?;
        let connection = self.connection.lock().await;
        let row: Option<(String, Option<String>, Option<String>)> = connection.query_row(
            "SELECT a.artifact_json, a.expires_at, g.expires_at
             FROM artifacts a JOIN artifact_delegations g ON g.artifact_id = a.id AND g.owner_id = a.owner_id
             WHERE g.owner_id = ?1 AND g.recipient_conversation_id = ?2 AND a.id = ?3",
            params![access.principal_id, conversation_id, reference.id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional().map_err(|_| ArtifactError::StoreUnavailable)?;
        let (json, artifact_expiry, grant_expiry) = row.ok_or(ArtifactError::NotFound)?;
        for expiry in [artifact_expiry.as_deref(), grant_expiry.as_deref()]
            .into_iter()
            .flatten()
        {
            if parse_expiry(expiry)? <= Utc::now() {
                return Err(ArtifactError::Expired);
            }
        }
        let artifact: Artifact =
            serde_json::from_str(&json).map_err(|_| ArtifactError::StoreUnavailable)?;
        if artifact.metadata.owner_id != access.principal_id {
            return Err(ArtifactError::NotFound);
        }
        validate_reference_identity(&artifact, reference)?;
        tracing::info!(audit_event = "artifact_delegated_resolved", artifact_id = %reference.id, recipient_conversation_id = %conversation_id, "delegated artifact resolved");
        Ok(artifact)
    }

    async fn describe_delegated(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        let conversation_id = access
            .conversation_id
            .as_deref()
            .ok_or(ArtifactError::NotFound)?;
        let connection = self.connection.lock().await;
        let row: Option<(String, String, i64, i64, String, Option<String>, Option<String>)> = connection.query_row(
            "SELECT a.owner_id, a.type_id, a.schema_version, a.revision, a.descriptor_json, a.expires_at, g.expires_at
             FROM artifacts a JOIN artifact_delegations g ON g.artifact_id = a.id AND g.owner_id = a.owner_id
             WHERE g.owner_id = ?1 AND g.recipient_conversation_id = ?2 AND a.id = ?3",
            params![access.principal_id, conversation_id, reference.id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?)),
        ).optional().map_err(|_| ArtifactError::StoreUnavailable)?;
        let (
            owner,
            type_id,
            schema_version,
            revision,
            descriptor_json,
            artifact_expiry,
            grant_expiry,
        ) = row.ok_or(ArtifactError::NotFound)?;
        if owner != access.principal_id {
            return Err(ArtifactError::NotFound);
        }
        if reference.type_id != type_id {
            return Err(ArtifactError::TypeMismatch);
        }
        if reference.schema_version != schema_version as u32 {
            return Err(ArtifactError::SchemaVersionMismatch);
        }
        if reference.revision != revision as u64 {
            return Err(ArtifactError::RevisionMismatch);
        }
        for expiry in [artifact_expiry.as_deref(), grant_expiry.as_deref()]
            .into_iter()
            .flatten()
        {
            if parse_expiry(expiry)? <= Utc::now() {
                return Err(ArtifactError::Expired);
            }
        }
        serde_json::from_str(&descriptor_json).map_err(|_| ArtifactError::StoreUnavailable)
    }

    async fn revoke(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<(), ArtifactError> {
        let conversation_id = access
            .conversation_id
            .as_deref()
            .ok_or(ArtifactError::InvalidScope)?;
        let connection = self.connection.lock().await;
        connection.execute(
            "DELETE FROM artifact_delegations WHERE owner_id = ?1 AND recipient_conversation_id = ?2 AND artifact_id = ?3",
            params![access.principal_id, conversation_id, reference.id.to_string()],
        ).map_err(|_| ArtifactError::StoreUnavailable)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_artifacts::{ArtifactPagePosition, ArtifactProvenance, ArtifactValidation};
    use serde_json::json;
    use uuid::Uuid;

    fn access() -> ArtifactAccessContext {
        ArtifactAccessContext {
            principal_id: "user-1".into(),
            conversation_id: Some("conversation-1".into()),
            run_id: Some(Uuid::from_u128(1)),
        }
    }

    fn new_artifact(scope: ArtifactScope) -> NewArtifact {
        NewArtifact {
            type_id: "temporal.resolved_datetime".into(),
            schema_version: 1,
            description: "Resolved event time".into(),
            scope,
            provenance: ArtifactProvenance {
                source: "test".into(),
                run_id: Some(Uuid::from_u128(1)),
                parents: Vec::new(),
            },
            validation: ArtifactValidation::Validated,
            expires_at: None,
            value: json!({"datetime":"2026-12-02T09:30:00+01:00","secret":"payload"}),
        }
    }

    #[tokio::test]
    async fn discovery_migration_normalizes_legacy_creation_and_expiry_timestamps() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let descriptor = store
            .create(
                &access(),
                new_artifact(ArtifactScope::Conversation {
                    conversation_id: "conversation-1".into(),
                }),
            )
            .await
            .unwrap();
        let mut connection = store.connection.lock().await;
        connection
            .execute(
                "DELETE FROM artifact_migrations WHERE migration_id = ?1",
                ["0017_artifact_discovery_index"],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE artifacts SET created_at = ?1, expires_at = ?2 WHERE id = ?3",
                params![
                    "2026-01-01T00:00:00+00:00",
                    "2026-01-01T00:00:01+00:00",
                    descriptor.reference.id.to_string()
                ],
            )
            .unwrap();

        migrate_artifact_discovery_timestamps(&mut connection).unwrap();

        let timestamps: (String, Option<String>) = connection
            .query_row(
                "SELECT created_at, expires_at FROM artifacts WHERE id = ?1",
                [descriptor.reference.id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(timestamps.0, "2026-01-01T00:00:00.000000000Z");
        assert_eq!(
            timestamps.1.as_deref(),
            Some("2026-01-01T00:00:01.000000000Z")
        );
    }

    #[tokio::test]
    async fn paginated_discovery_returns_stable_pages_and_includes_delegated_artifacts() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let parent = access();
        let scope = ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        };
        for index in 0..3 {
            let mut artifact = new_artifact(scope.clone());
            artifact.type_id = format!("test.item.{index}");
            store.create(&parent, artifact).await.unwrap();
        }
        let child = ArtifactAccessContext {
            principal_id: "user-1".into(),
            conversation_id: None,
            run_id: Some(Uuid::from_u128(77)),
        };
        let delegated = store
            .create(
                &child,
                new_artifact(ArtifactScope::Run {
                    run_id: Uuid::from_u128(77),
                }),
            )
            .await
            .unwrap();
        store.grant(&parent, &delegated.reference).await.unwrap();

        let query = ArtifactPageQuery {
            limit: 2,
            type_id: None,
            created_after: None,
            created_before: None,
            after: None,
        };
        let first = store.list_scope(&parent, &scope, &query).await.unwrap();
        assert_eq!(first.artifacts.len(), 2);
        assert!(first.has_more);
        let last = first.artifacts.last().unwrap();
        let next = ArtifactPageQuery {
            after: Some(ArtifactPagePosition {
                created_at: last.created_at,
                artifact_id: last.reference.id,
            }),
            ..query
        };
        let second = store.list_scope(&parent, &scope, &next).await.unwrap();
        assert_eq!(second.artifacts.len(), 2);
        assert!(!second.has_more);
        let ids = first
            .artifacts
            .iter()
            .chain(&second.artifacts)
            .map(|descriptor| descriptor.reference.id)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), 4);
        assert!(ids.contains(&delegated.reference.id));
    }

    #[tokio::test]
    async fn delegated_artifact_survives_parent_run_changes_and_is_revoked_on_conversation_deletion()
     {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let child = ArtifactAccessContext {
            principal_id: "user-1".into(),
            conversation_id: None,
            run_id: Some(Uuid::from_u128(10)),
        };
        let descriptor = store
            .create(
                &child,
                new_artifact(ArtifactScope::Run {
                    run_id: Uuid::from_u128(10),
                }),
            )
            .await
            .unwrap();
        let parent = access();
        store.grant(&parent, &descriptor.reference).await.unwrap();
        let next_run = ArtifactAccessContext {
            run_id: Some(Uuid::from_u128(99)),
            ..parent.clone()
        };
        assert!(
            store
                .get_delegated(&next_run, &descriptor.reference)
                .await
                .is_ok()
        );
        assert!(
            store
                .describe_delegated(&next_run, &descriptor.reference)
                .await
                .is_ok()
        );
        let other = ArtifactAccessContext {
            conversation_id: Some("other-conversation".into()),
            ..next_run.clone()
        };
        assert_eq!(
            store.get_delegated(&other, &descriptor.reference).await,
            Err(ArtifactError::NotFound)
        );
        store
            .delete_scope(
                "user-1",
                &ArtifactScope::Conversation {
                    conversation_id: "conversation-1".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(
            store.get_delegated(&next_run, &descriptor.reference).await,
            Err(ArtifactError::NotFound)
        );
    }

    #[tokio::test]
    async fn migrates_legacy_datetime_payloads_without_changing_references() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let mut legacy = new_artifact(ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        });
        legacy.value = json!({
            "datetime": "2026-01-15T12:00:00+01:00",
            "timezone": "Europe/Madrid"
        });
        let descriptor = store.create(&owner, legacy).await.unwrap();
        assert_eq!(descriptor.reference.schema_version, 1);
        assert_eq!(descriptor.reference.revision, 1);

        {
            let mut connection = store.connection.lock().await;
            connection
                .execute(
                    "DELETE FROM artifact_migrations WHERE migration_id = ?1",
                    ["0015_temporal_datetime_metadata"],
                )
                .unwrap();
            assert_eq!(
                migrate_temporal_datetime_artifacts(&mut connection).unwrap(),
                1
            );
            // The marker makes the migration idempotent.
            assert_eq!(
                migrate_temporal_datetime_artifacts(&mut connection).unwrap(),
                0
            );
        }

        let migrated = store.get(&owner, &descriptor.reference).await.unwrap();
        assert_eq!(migrated.reference(), descriptor.reference);
        assert_eq!(migrated.metadata.schema_version, 1);
        assert_eq!(migrated.metadata.revision, 1);
        assert_eq!(migrated.value["date"], "2026-01-15");
        assert_eq!(migrated.value["utc_offset"], "+01:00");
        assert_eq!(migrated.value["abbreviation"], "CET");
        assert_eq!(migrated.value["unix_timestamp"], 1768474800_i64);
        assert_eq!(migrated.value["unix_timestamp_millis"], 1768474800000_i64);
        assert_eq!(
            migrated.value["original_expression"],
            TEMPORAL_UNKNOWN_SENTINEL
        );
        assert_eq!(migrated.value["resolved_at"], TEMPORAL_UNKNOWN_SENTINEL);
        assert_eq!(
            migrated.value["interpretation"]["kind"],
            TEMPORAL_UNKNOWN_SENTINEL
        );
        assert_eq!(
            migrated.value["interpretation"]["timezone"],
            "Europe/Madrid"
        );
    }

    #[tokio::test]
    async fn open_migrates_file_backed_timezone_converted_artifacts_and_preserves_references() {
        let path =
            std::env::temp_dir().join(format!("eme-legacy-artifacts-{}.sqlite", Uuid::new_v4()));
        let owner = access();
        let store = SqliteArtifactStore::open(&path).unwrap();
        let mut legacy = new_artifact(ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        });
        legacy.value = json!({
            "datetime": "2026-01-15T11:00:00Z",
            "transformation": {
                "source_timezone": "UTC",
                "target_timezone": "Europe/Madrid",
                "derived_at": "2026-01-15T11:00:00Z"
            }
        });
        let descriptor = store.create(&owner, legacy).await.unwrap();

        // Simulate the legacy persisted representation, then close the store so
        // the public open path—not a direct migration helper call—does the work.
        let mut serialized =
            serde_json::to_value(store.get(&owner, &descriptor.reference).await.unwrap()).unwrap();
        serialized["value"] = json!({
            "datetime": "2026-01-15T11:00:00Z",
            "transformation": {
                "source_timezone": "UTC",
                "target_timezone": "Europe/Madrid",
                "derived_at": "2026-01-15T11:00:00Z"
            }
        });
        {
            let connection = store.connection.lock().await;
            connection
                .execute(
                    "UPDATE artifacts SET artifact_json = ?1 WHERE id = ?2",
                    params![
                        serde_json::to_string(&serialized).unwrap(),
                        descriptor.reference.id.to_string()
                    ],
                )
                .unwrap();
            connection
                .execute(
                    "DELETE FROM artifact_migrations WHERE migration_id = ?1",
                    ["0015_temporal_datetime_metadata"],
                )
                .unwrap();
        }
        drop(store);

        let reopened = SqliteArtifactStore::open(&path).unwrap();
        let migrated = reopened.get(&owner, &descriptor.reference).await.unwrap();
        assert_eq!(migrated.reference(), descriptor.reference);
        assert_eq!(migrated.value["timezone"], "Europe/Madrid");
        assert_eq!(migrated.value["date"], "2026-01-15");
        assert_eq!(migrated.value["utc_offset"], "+01:00");
        assert_eq!(migrated.value["abbreviation"], "CET");
        assert_eq!(migrated.value["interpretation"]["timezone"], "UTC");
        assert_eq!(migrated.metadata.schema_version, 1);
        assert_eq!(migrated.metadata.revision, 1);
        drop(reopened);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }

    #[tokio::test]
    async fn migrates_datetime_without_known_timezone_using_explicit_sentinels() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let mut legacy = new_artifact(ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        });
        legacy.value = json!({"datetime": "2026-01-15T12:00:00+01:00"});
        let descriptor = store.create(&owner, legacy).await.unwrap();

        let mut connection = store.connection.lock().await;
        connection
            .execute(
                "DELETE FROM artifact_migrations WHERE migration_id = ?1",
                ["0015_temporal_datetime_metadata"],
            )
            .unwrap();
        migrate_temporal_datetime_artifacts(&mut connection).unwrap();
        drop(connection);

        let migrated = store.get(&owner, &descriptor.reference).await.unwrap();
        assert_eq!(migrated.value["timezone"], TEMPORAL_UNKNOWN_SENTINEL);
        assert_eq!(migrated.value["date"], "2026-01-15");
        assert_eq!(migrated.value["utc_offset"], "+01:00");
        assert_eq!(migrated.value["abbreviation"], TEMPORAL_UNKNOWN_SENTINEL);
        assert_eq!(
            migrated.value["interpretation"]["timezone"],
            TEMPORAL_UNKNOWN_SENTINEL
        );
    }

    #[tokio::test]
    async fn lists_only_validated_artifacts_created_by_the_exact_run() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let conversation_scope = ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        };
        let validated = store
            .create(&owner, new_artifact(conversation_scope.clone()))
            .await
            .unwrap();

        let mut unverified = new_artifact(conversation_scope.clone());
        unverified.validation = ArtifactValidation::Unverified;
        store.create(&owner, unverified).await.unwrap();

        let mut other_run = new_artifact(conversation_scope);
        other_run.provenance.run_id = Some(Uuid::from_u128(2));
        store.create(&owner, other_run).await.unwrap();

        // The temporary conversation may already be gone when this API is called.
        let run_access = ArtifactAccessContext {
            conversation_id: None,
            ..owner.clone()
        };
        let listed = store.list_created_by_run(&run_access).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].reference(), validated.reference);

        let mut another_run_access = run_access;
        another_run_access.run_id = Some(Uuid::from_u128(2));
        let other_run_artifacts = store
            .list_created_by_run(&another_run_access)
            .await
            .unwrap();
        assert_eq!(other_run_artifacts.len(), 1);
    }

    #[tokio::test]
    async fn persists_artifacts_and_authorizes_every_read() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let descriptor = store
            .create(
                &owner,
                new_artifact(ArtifactScope::Conversation {
                    conversation_id: "conversation-1".into(),
                }),
            )
            .await
            .unwrap();

        let resolved = store.get(&owner, &descriptor.reference).await.unwrap();
        assert_eq!(resolved.value["secret"], "payload");
        assert_eq!(
            store.describe(&owner, &descriptor.reference).await.unwrap(),
            descriptor
        );

        let mut other_user = owner.clone();
        other_user.principal_id = "user-2".into();
        assert_eq!(
            store.get(&other_user, &descriptor.reference).await,
            Err(ArtifactError::AccessDenied)
        );
        assert_eq!(
            store.describe(&other_user, &descriptor.reference).await,
            Err(ArtifactError::AccessDenied)
        );

        let mut other_conversation = owner.clone();
        other_conversation.conversation_id = Some("conversation-2".into());
        assert_eq!(
            store.get(&other_conversation, &descriptor.reference).await,
            Err(ArtifactError::InvalidScope)
        );
    }

    #[tokio::test]
    async fn run_scoped_artifact_is_not_visible_from_another_run() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let descriptor = store
            .create(
                &owner,
                new_artifact(ArtifactScope::Run {
                    run_id: Uuid::from_u128(1),
                }),
            )
            .await
            .unwrap();
        let mut another_run = owner;
        another_run.run_id = Some(Uuid::from_u128(2));
        assert_eq!(
            store.get(&another_run, &descriptor.reference).await,
            Err(ArtifactError::InvalidScope)
        );
    }

    #[tokio::test]
    async fn descriptor_reads_do_not_expose_payload_values() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let descriptor = store
            .create(
                &owner,
                new_artifact(ArtifactScope::Conversation {
                    conversation_id: "conversation-1".into(),
                }),
            )
            .await
            .unwrap();
        let descriptor = store.describe(&owner, &descriptor.reference).await.unwrap();
        let json = serde_json::to_string(&descriptor).unwrap();
        assert!(!json.contains("payload"));
        assert!(!json.contains("2026-12-02T09:30:00"));
    }
    #[tokio::test]
    async fn artifact_survives_database_reopen() {
        let path = std::env::temp_dir().join(format!("eme-artifacts-{}.sqlite", Uuid::new_v4()));
        let owner = access();
        let store = SqliteArtifactStore::open(&path).unwrap();
        let descriptor = store
            .create(
                &owner,
                new_artifact(ArtifactScope::Conversation {
                    conversation_id: "conversation-1".into(),
                }),
            )
            .await
            .unwrap();
        drop(store);

        let reopened = SqliteArtifactStore::open(&path).unwrap();
        let resolved = reopened.get(&owner, &descriptor.reference).await.unwrap();
        assert_eq!(resolved.value["datetime"], "2026-12-02T09:30:00+01:00");
        drop(reopened);
        let _ = std::fs::remove_file(path);
    }
    #[tokio::test]
    async fn expired_artifacts_are_rejected_and_pruned() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let mut artifact = new_artifact(ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        });
        artifact.expires_at = Some(Utc::now() - chrono::Duration::seconds(1));
        let descriptor = store.create(&owner, artifact).await.unwrap();

        assert_eq!(
            store.get(&owner, &descriptor.reference).await,
            Err(ArtifactError::Expired)
        );
        assert_eq!(
            store.describe(&owner, &descriptor.reference).await,
            Err(ArtifactError::Expired)
        );
        assert_eq!(store.prune_expired(Utc::now()).await.unwrap(), 1);
        assert_eq!(
            store.get(&owner, &descriptor.reference).await,
            Err(ArtifactError::NotFound)
        );
    }

    #[tokio::test]
    async fn delete_owner_removes_only_that_owners_artifacts() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let descriptor = store
            .create(
                &owner,
                new_artifact(ArtifactScope::Conversation {
                    conversation_id: "conversation-1".into(),
                }),
            )
            .await
            .unwrap();
        let mut other = owner.clone();
        other.principal_id = "user-2".into();
        other.conversation_id = Some("conversation-2".into());
        store
            .create(
                &other,
                new_artifact(ArtifactScope::Conversation {
                    conversation_id: "conversation-2".into(),
                }),
            )
            .await
            .unwrap();

        assert_eq!(store.delete_owner("user-1").await.unwrap(), 1);
        assert_eq!(
            store.get(&owner, &descriptor.reference).await,
            Err(ArtifactError::NotFound)
        );
        assert_eq!(store.delete_owner("user-2").await.unwrap(), 1);
    }

    #[tokio::test]
    async fn owner_deletion_rejects_an_empty_owner_identifier() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        assert!(matches!(
            store.delete_owner(" ").await,
            Err(ArtifactError::InvalidMetadata(_))
        ));
    }

    #[tokio::test]
    async fn rejects_payloads_over_the_configured_size_limit() {
        let store = SqliteArtifactStore::open_in_memory()
            .unwrap()
            .with_max_payload_bytes(8);
        let mut artifact = new_artifact(ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        });
        artifact.value = json!({"value": "payload larger than eight bytes"});
        let error = store.create(&access(), artifact).await.unwrap_err();
        assert!(matches!(
            error,
            ArtifactError::PayloadTooLarge { max_bytes: 8, .. }
        ));
    }

    #[tokio::test]
    async fn lists_payload_free_descriptors_only_for_the_authorized_scope() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let scope = ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        };
        let first = store
            .create(&owner, new_artifact(scope.clone()))
            .await
            .unwrap();
        let mut expired = new_artifact(scope.clone());
        expired.expires_at = Some(Utc::now() - chrono::Duration::seconds(1));
        store.create(&owner, expired).await.unwrap();

        let mut other_conversation = owner.clone();
        other_conversation.conversation_id = Some("conversation-2".into());
        store
            .create(
                &other_conversation,
                new_artifact(ArtifactScope::Conversation {
                    conversation_id: "conversation-2".into(),
                }),
            )
            .await
            .unwrap();

        let mut other_owner = owner.clone();
        other_owner.principal_id = "user-2".into();
        store
            .create(&other_owner, new_artifact(scope.clone()))
            .await
            .unwrap();

        let query = ArtifactPageQuery {
            limit: 100,
            type_id: None,
            created_after: None,
            created_before: None,
            after: None,
        };
        let page = store.list_scope(&owner, &scope, &query).await.unwrap();
        assert_eq!(page.artifacts.len(), 1);
        assert_eq!(page.artifacts[0], first);
        let serialized = serde_json::to_string(&page.artifacts).unwrap();
        assert!(!serialized.contains("payload"));

        let unauthorized_scope = ArtifactScope::Conversation {
            conversation_id: "conversation-2".into(),
        };
        assert_eq!(
            store.list_scope(&owner, &unauthorized_scope, &query).await,
            Err(ArtifactError::InvalidScope)
        );
    }

    #[tokio::test]
    async fn delete_scope_only_removes_artifacts_for_the_requested_owner_and_scope() {
        let store = SqliteArtifactStore::open_in_memory().unwrap();
        let owner = access();
        let descriptor = store
            .create(
                &owner,
                new_artifact(ArtifactScope::Conversation {
                    conversation_id: "conversation-1".into(),
                }),
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .delete_scope(
                    "user-2",
                    &ArtifactScope::Conversation {
                        conversation_id: "conversation-1".into(),
                    },
                )
                .await
                .unwrap(),
            0
        );
        assert!(store.get(&owner, &descriptor.reference).await.is_ok());
        assert_eq!(
            store
                .delete_scope(
                    "user-1",
                    &ArtifactScope::Conversation {
                        conversation_id: "conversation-1".into(),
                    },
                )
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store.get(&owner, &descriptor.reference).await,
            Err(ArtifactError::NotFound)
        );
    }
}
