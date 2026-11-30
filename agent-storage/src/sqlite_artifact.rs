//! SQLite-backed durable implementation of the runtime artifact store.

use std::{path::Path, sync::Arc};

use agent_artifacts::{
    Artifact, ArtifactAccessContext, ArtifactDescriptor, ArtifactError, ArtifactId,
    ArtifactMetadata, ArtifactRef, ArtifactScope, ArtifactStore, ArtifactValidation,
    DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES, NewArtifact,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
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
        let connection = self.connection.lock().await;
        let deleted = connection
            .execute(
                "DELETE FROM artifacts WHERE owner_id = ?1 AND scope_kind = ?2 AND scope_id = ?3",
                params![owner_id, kind, id],
            )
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
        let connection = self.connection.lock().await;
        let deleted = connection
            .execute("DELETE FROM artifacts WHERE owner_id = ?1", [owner_id])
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
        let connection = self.connection.lock().await;
        let deleted = connection
            .execute(
                "DELETE FROM artifacts WHERE expires_at IS NOT NULL AND expires_at <= ?1",
                [now.to_rfc3339()],
            )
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
        let connection = Connection::open(path).map_err(|_| ArtifactError::StoreUnavailable)?;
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
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            max_payload_bytes: DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES,
        })
    }

    /// Create an isolated in-memory SQLite artifact store.
    pub fn open_in_memory() -> Result<Self, ArtifactError> {
        let connection =
            Connection::open_in_memory().map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch(include_str!("../migrations/0012_artifacts.sql"))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch(include_str!("../migrations/0013_artifact_expiration.sql"))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            max_payload_bytes: DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES,
        })
    }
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

fn parse_expiry(value: &str) -> Result<DateTime<Utc>, ArtifactError> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| ArtifactError::StoreUnavailable)
}

#[async_trait]
impl ArtifactStore for SqliteArtifactStore {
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
                    artifact.metadata.created_at.to_rfc3339(),
                    descriptor_json,
                    artifact_json,
                    artifact.metadata.expires_at.map(|value| value.to_rfc3339())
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_artifacts::{ArtifactProvenance, ArtifactValidation};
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
