//! SQLite-backed durable implementation of the runtime artifact store.

use std::{path::Path, sync::Arc};

use agent_runtime::{
    Artifact, ArtifactAccessContext, ArtifactDescriptor, ArtifactError, ArtifactId,
    ArtifactMetadata, ArtifactProvenance, ArtifactRef, ArtifactScope, ArtifactStore,
    ArtifactValidation, NewArtifact,
};
use async_trait::async_trait;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Clone)]
pub struct SqliteArtifactStore {
    connection: Arc<Mutex<Connection>>,
}

impl SqliteArtifactStore {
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
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// Create an isolated in-memory SQLite artifact store.
    pub fn open_in_memory() -> Result<Self, ArtifactError> {
        let connection =
            Connection::open_in_memory().map_err(|_| ArtifactError::StoreUnavailable)?;
        connection
            .execute_batch(include_str!("../migrations/0012_artifacts.sql"))
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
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
            },
            value: new_artifact.value,
        };
        let descriptor = artifact.descriptor();
        let (scope_kind, scope_id) = scope_parts(&artifact.metadata.scope);
        let artifact_json =
            serde_json::to_string(&artifact).map_err(|_| ArtifactError::StoreUnavailable)?;
        let descriptor_json =
            serde_json::to_string(&descriptor).map_err(|_| ArtifactError::StoreUnavailable)?;
        let connection = self.connection.lock().await;
        connection
            .execute(
                "INSERT INTO artifacts (id, owner_id, scope_kind, scope_id, type_id, schema_version, revision, created_at, descriptor_json, artifact_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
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
                    artifact_json
                ],
            )
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        Ok(descriptor)
    }

    async fn get(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<Artifact, ArtifactError> {
        let connection = self.connection.lock().await;
        let json: Option<String> = connection
            .query_row(
                "SELECT artifact_json FROM artifacts WHERE id = ?1",
                [reference.id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let json = json.ok_or(ArtifactError::NotFound)?;
        let artifact: Artifact =
            serde_json::from_str(&json).map_err(|_| ArtifactError::StoreUnavailable)?;
        validate_reference(access, &artifact, reference)?;
        Ok(artifact)
    }

    async fn describe(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        let connection = self.connection.lock().await;
        let row: Option<(String, String, String, String, i64, i64, String)> = connection
            .query_row(
                "SELECT owner_id, scope_kind, scope_id, type_id, schema_version, revision, descriptor_json FROM artifacts WHERE id = ?1",
                [reference.id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?)),
            )
            .optional()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let (owner, scope_kind, scope_id, type_id, schema_version, revision, descriptor_json) =
            row.ok_or(ArtifactError::NotFound)?;
        if owner != access.principal_id {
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
        serde_json::from_str(&descriptor_json).map_err(|_| ArtifactError::StoreUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            value: json!({"datetime":"2026-12-02T09:30:00+01:00","secret":"payload"}),
        }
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
}
