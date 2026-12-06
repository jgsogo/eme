//! Process-local artifact store used by tests and lightweight deployments.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use super::{
    Artifact, ArtifactAccessContext, ArtifactDescriptor, ArtifactError, ArtifactId,
    ArtifactMetadata, ArtifactPage, ArtifactPageQuery, ArtifactRef, ArtifactScope, ArtifactStore,
    NewArtifact,
};

pub const DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES: usize = 1_048_576;

/// In-memory implementation for local execution and deterministic tests.
///
/// Values are immutable after creation. A later change must create a new
/// artifact and link it to the previous revision through provenance.
#[derive(Debug, Clone)]
pub struct InMemoryArtifactStore {
    artifacts: Arc<RwLock<HashMap<ArtifactId, Artifact>>>,
    delegations: Arc<RwLock<HashMap<(String, String, ArtifactId), Option<DateTime<Utc>>>>>,
    max_payload_bytes: usize,
}

impl Default for InMemoryArtifactStore {
    fn default() -> Self {
        Self {
            artifacts: Arc::new(RwLock::new(HashMap::new())),
            delegations: Arc::new(RwLock::new(HashMap::new())),
            max_payload_bytes: DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES,
        }
    }
}

impl InMemoryArtifactStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Configure the maximum serialized payload size accepted by this store.
    pub fn with_max_payload_bytes(mut self, max_payload_bytes: usize) -> Self {
        self.max_payload_bytes = max_payload_bytes;
        self
    }

    fn validate_scope(
        access: &ArtifactAccessContext,
        scope: &ArtifactScope,
    ) -> Result<(), ArtifactError> {
        if access.principal_id.trim().is_empty() {
            return Err(ArtifactError::InvalidMetadata(
                "principal_id must not be empty".into(),
            ));
        }

        let allowed = match scope {
            ArtifactScope::Run { run_id } => access.run_id == Some(*run_id),
            ArtifactScope::Conversation { conversation_id } => {
                !conversation_id.trim().is_empty()
                    && access.conversation_id.as_deref() == Some(conversation_id.as_str())
            }
        };

        if allowed {
            Ok(())
        } else {
            Err(ArtifactError::InvalidScope)
        }
    }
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

#[async_trait]
impl ArtifactStore for InMemoryArtifactStore {
    async fn create(
        &self,
        access: &ArtifactAccessContext,
        artifact: NewArtifact,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        if artifact.type_id.trim().is_empty() {
            return Err(ArtifactError::InvalidMetadata(
                "type_id must not be empty".into(),
            ));
        }
        if artifact.schema_version == 0 {
            return Err(ArtifactError::InvalidMetadata(
                "schema_version must be greater than zero".into(),
            ));
        }
        if artifact.description.trim().is_empty() {
            return Err(ArtifactError::InvalidMetadata(
                "description must not be empty".into(),
            ));
        }
        Self::validate_scope(access, &artifact.scope)?;
        let actual_bytes = serde_json::to_vec(&artifact.value)
            .map_err(|_| ArtifactError::StoreUnavailable)?
            .len();
        if actual_bytes > self.max_payload_bytes {
            return Err(ArtifactError::PayloadTooLarge {
                max_bytes: self.max_payload_bytes,
                actual_bytes,
            });
        }

        let id = ArtifactId::new();
        let value = Artifact {
            id,
            metadata: ArtifactMetadata {
                type_id: artifact.type_id,
                schema_version: artifact.schema_version,
                revision: 1,
                description: artifact.description,
                owner_id: access.principal_id.clone(),
                scope: artifact.scope,
                provenance: artifact.provenance,
                validation: artifact.validation,
                created_at: Utc::now(),
                expires_at: artifact.expires_at,
            },
            value: artifact.value,
        };

        let descriptor = value.descriptor();
        self.artifacts
            .write()
            .map_err(|_| ArtifactError::StoreUnavailable)?
            .insert(id, value);

        Ok(descriptor)
    }

    async fn get(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<Artifact, ArtifactError> {
        let artifacts = self
            .artifacts
            .read()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let artifact = artifacts
            .get(&reference.id)
            .ok_or(ArtifactError::NotFound)?;

        if artifact.metadata.owner_id != access.principal_id {
            return Err(ArtifactError::AccessDenied);
        }

        Self::validate_scope(access, &artifact.metadata.scope)?;
        if artifact
            .metadata
            .expires_at
            .as_ref()
            .is_some_and(|expires_at| expires_at <= &Utc::now())
        {
            return Err(ArtifactError::Expired);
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

        Ok(artifact.clone())
    }

    async fn describe(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        let artifacts = self
            .artifacts
            .read()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let artifact = artifacts
            .get(&reference.id)
            .ok_or(ArtifactError::NotFound)?;

        if artifact.metadata.owner_id != access.principal_id {
            return Err(ArtifactError::AccessDenied);
        }
        Self::validate_scope(access, &artifact.metadata.scope)?;
        if artifact
            .metadata
            .expires_at
            .as_ref()
            .is_some_and(|expires_at| expires_at <= &Utc::now())
        {
            return Err(ArtifactError::Expired);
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

        Ok(artifact.descriptor())
    }

    async fn list_scope(
        &self,
        access: &ArtifactAccessContext,
        scope: &ArtifactScope,
        query: &ArtifactPageQuery,
    ) -> Result<ArtifactPage, ArtifactError> {
        Self::validate_scope(access, scope)?;
        query.validate()?;
        let now = Utc::now();
        let artifacts = self
            .artifacts
            .read()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let delegations = self
            .delegations
            .read()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let mut matches = artifacts
            .values()
            .filter(|artifact| artifact.metadata.owner_id == access.principal_id)
            .filter(|artifact| {
                let in_scope = match (&artifact.metadata.scope, scope) {
                    (ArtifactScope::Run { run_id: left }, ArtifactScope::Run { run_id: right }) => {
                        left == right
                    }
                    (
                        ArtifactScope::Conversation {
                            conversation_id: left,
                        },
                        ArtifactScope::Conversation {
                            conversation_id: right,
                        },
                    ) => left == right,
                    _ => false,
                };
                let delegated = match scope {
                    ArtifactScope::Conversation { conversation_id } => delegations
                        .get(&(
                            access.principal_id.clone(),
                            conversation_id.clone(),
                            artifact.id,
                        ))
                        .is_some_and(|expiry| expiry.as_ref().is_none_or(|expiry| expiry > &now)),
                    ArtifactScope::Run { .. } => false,
                };
                in_scope || delegated
            })
            .filter(|artifact| {
                artifact
                    .metadata
                    .expires_at
                    .as_ref()
                    .is_none_or(|expiry| expiry > &now)
            })
            .filter(|artifact| {
                query
                    .type_id
                    .as_ref()
                    .is_none_or(|type_id| &artifact.metadata.type_id == type_id)
            })
            .filter(|artifact| {
                query
                    .created_after
                    .as_ref()
                    .is_none_or(|after| &artifact.metadata.created_at >= after)
            })
            .filter(|artifact| {
                query
                    .created_before
                    .as_ref()
                    .is_none_or(|before| &artifact.metadata.created_at < before)
            })
            .filter(|artifact| match &query.after {
                Some(position) => {
                    artifact.metadata.created_at < position.created_at
                        || (artifact.metadata.created_at == position.created_at
                            && artifact.id.to_string() < position.artifact_id.to_string())
                }
                None => true,
            })
            .collect::<Vec<_>>();
        matches.sort_by(|left, right| {
            right
                .metadata
                .created_at
                .cmp(&left.metadata.created_at)
                .then_with(|| right.id.to_string().cmp(&left.id.to_string()))
        });
        let has_more = matches.len() > query.limit;
        matches.truncate(query.limit);
        Ok(ArtifactPage {
            artifacts: matches
                .into_iter()
                .map(|artifact| artifact.descriptor())
                .collect(),
            has_more,
        })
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
        let artifacts = self
            .artifacts
            .read()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let artifact = artifacts
            .get(&reference.id)
            .ok_or(ArtifactError::NotFound)?;
        if artifact.metadata.owner_id != access.principal_id {
            return Err(ArtifactError::AccessDenied);
        }
        validate_reference_identity(artifact, reference)?;
        if artifact
            .metadata
            .expires_at
            .as_ref()
            .is_some_and(|expiry| expiry <= &Utc::now())
        {
            return Err(ArtifactError::Expired);
        }
        let descriptor = artifact.descriptor();
        let expires_at = artifact.metadata.expires_at.clone();
        drop(artifacts);
        self.delegations
            .write()
            .map_err(|_| ArtifactError::StoreUnavailable)?
            .insert(
                (
                    access.principal_id.clone(),
                    conversation_id.to_owned(),
                    reference.id,
                ),
                expires_at,
            );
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
        let key = (
            access.principal_id.clone(),
            conversation_id.to_owned(),
            reference.id,
        );
        let delegations = self
            .delegations
            .read()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let expiry = delegations.get(&key).ok_or(ArtifactError::NotFound)?;
        if expiry.as_ref().is_some_and(|value| value <= &Utc::now()) {
            return Err(ArtifactError::Expired);
        }
        let artifacts = self
            .artifacts
            .read()
            .map_err(|_| ArtifactError::StoreUnavailable)?;
        let artifact = artifacts
            .get(&reference.id)
            .ok_or(ArtifactError::NotFound)?;
        if artifact.metadata.owner_id != access.principal_id {
            return Err(ArtifactError::NotFound);
        }
        if artifact
            .metadata
            .expires_at
            .as_ref()
            .is_some_and(|value| value <= &Utc::now())
        {
            return Err(ArtifactError::Expired);
        }
        validate_reference_identity(artifact, reference)?;
        Ok(artifact.clone())
    }

    async fn describe_delegated(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        self.get_delegated(access, reference)
            .await
            .map(|artifact| artifact.descriptor())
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
        self.delegations
            .write()
            .map_err(|_| ArtifactError::StoreUnavailable)?
            .remove(&(
                access.principal_id.clone(),
                conversation_id.to_owned(),
                reference.id,
            ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ArtifactPagePosition, ArtifactValidation};
    use chrono::Duration;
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
            provenance: super::super::ArtifactProvenance {
                source: "temporal.resolve".into(),
                run_id: Some(Uuid::from_u128(1)),
                parents: Vec::new(),
            },
            validation: ArtifactValidation::Validated,
            expires_at: None,
            value: serde_json::json!({"datetime":"2026-12-02T09:30:00+01:00"}),
        }
    }

    #[tokio::test]
    async fn creates_and_resolves_an_immutable_artifact() {
        let store = InMemoryArtifactStore::new();
        let access = access();
        let descriptor = store
            .create(
                &access,
                new_artifact(ArtifactScope::Run {
                    run_id: Uuid::from_u128(1),
                }),
            )
            .await
            .unwrap();
        assert_eq!(descriptor.reference.type_id, "temporal.resolved_datetime");
        let resolved = store.get(&access, &descriptor.reference).await.unwrap();
        assert_eq!(resolved.value["datetime"], "2026-12-02T09:30:00+01:00");
        assert_eq!(resolved.reference(), descriptor.reference);
    }

    #[tokio::test]
    async fn rejects_payloads_over_the_configured_size_limit() {
        let store = InMemoryArtifactStore::new().with_max_payload_bytes(8);
        let artifact = NewArtifact {
            value: serde_json::json!({"value": "payload larger than eight bytes"}),
            ..new_artifact(ArtifactScope::Conversation {
                conversation_id: "conversation-1".into(),
            })
        };
        assert!(matches!(
            store.create(&access(), artifact).await,
            Err(ArtifactError::PayloadTooLarge { max_bytes: 8, .. })
        ));
    }

    #[tokio::test]
    async fn artifact_id_does_not_grant_cross_user_access() {
        let store = InMemoryArtifactStore::new();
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
        let mut other = owner;
        other.principal_id = "user-2".into();
        assert_eq!(
            store.get(&other, &descriptor.reference).await,
            Err(ArtifactError::AccessDenied)
        );
    }

    #[tokio::test]
    async fn run_scoped_artifact_cannot_be_read_from_another_run() {
        let store = InMemoryArtifactStore::new();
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
        let mut other_run = owner;
        other_run.run_id = Some(Uuid::from_u128(2));
        assert_eq!(
            store.get(&other_run, &descriptor.reference).await,
            Err(ArtifactError::InvalidScope)
        );
    }

    #[tokio::test]
    async fn conversation_scoped_artifact_can_be_reused_by_another_run() {
        let store = InMemoryArtifactStore::new();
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
        let mut next_run = owner;
        next_run.run_id = Some(Uuid::from_u128(2));
        assert!(store.get(&next_run, &descriptor.reference).await.is_ok());
    }

    #[tokio::test]
    async fn rejects_forged_type_and_revision_information() {
        let store = InMemoryArtifactStore::new();
        let access = access();
        let descriptor = store
            .create(
                &access,
                new_artifact(ArtifactScope::Run {
                    run_id: Uuid::from_u128(1),
                }),
            )
            .await
            .unwrap();
        let mut forged_type = descriptor.reference.clone();
        forged_type.type_id = "calendar.event".into();
        assert_eq!(
            store.get(&access, &forged_type).await,
            Err(ArtifactError::TypeMismatch)
        );
        let mut forged_revision = descriptor.reference;
        forged_revision.revision = 2;
        assert_eq!(
            store.get(&access, &forged_revision).await,
            Err(ArtifactError::RevisionMismatch)
        );
    }

    #[tokio::test]
    async fn rejects_invalid_metadata_and_scope_on_creation() {
        let store = InMemoryArtifactStore::new();
        let access = access();
        let mut invalid = new_artifact(ArtifactScope::Run {
            run_id: Uuid::from_u128(1),
        });
        invalid.type_id.clear();
        assert!(matches!(
            store.create(&access, invalid).await,
            Err(ArtifactError::InvalidMetadata(_))
        ));
        assert_eq!(
            store
                .create(
                    &access,
                    new_artifact(ArtifactScope::Run {
                        run_id: Uuid::from_u128(2),
                    })
                )
                .await,
            Err(ArtifactError::InvalidScope)
        );
    }

    #[tokio::test]
    async fn scope_discovery_uses_stable_keyset_pages_and_includes_delegated_artifacts() {
        let store = InMemoryArtifactStore::new();
        let parent = access();
        let scope = ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        };
        for _ in 0..3 {
            store
                .create(&parent, new_artifact(scope.clone()))
                .await
                .unwrap();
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
            ..query.clone()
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

    async fn delegated_artifacts_are_available_across_parent_runs_only_in_the_granted_conversation()
    {
        let store = InMemoryArtifactStore::new();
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
        let parent = ArtifactAccessContext {
            principal_id: "user-1".into(),
            conversation_id: Some("parent-conversation".into()),
            run_id: Some(Uuid::from_u128(20)),
        };
        store.grant(&parent, &descriptor.reference).await.unwrap();
        let next_run = ArtifactAccessContext {
            run_id: Some(Uuid::from_u128(21)),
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
        store
            .revoke(&next_run, &descriptor.reference)
            .await
            .unwrap();
        assert_eq!(
            store.get_delegated(&next_run, &descriptor.reference).await,
            Err(ArtifactError::NotFound)
        );
        let other_conversation = ArtifactAccessContext {
            conversation_id: Some("other".into()),
            ..next_run.clone()
        };
        assert_eq!(
            store
                .get_delegated(&other_conversation, &descriptor.reference)
                .await,
            Err(ArtifactError::NotFound)
        );
        let other_user = ArtifactAccessContext {
            principal_id: "user-2".into(),
            ..next_run
        };
        assert_eq!(
            store
                .get_delegated(&other_user, &descriptor.reference)
                .await,
            Err(ArtifactError::NotFound)
        );
    }

    #[tokio::test]
    async fn expired_artifacts_cannot_be_resolved_or_described() {
        let store = InMemoryArtifactStore::new();
        let access = access();
        let mut artifact = new_artifact(ArtifactScope::Conversation {
            conversation_id: "conversation-1".into(),
        });
        artifact.expires_at = Some(Utc::now() - Duration::seconds(1));
        let descriptor = store.create(&access, artifact).await.unwrap();
        assert_eq!(
            store.get(&access, &descriptor.reference).await,
            Err(ArtifactError::Expired)
        );
        assert_eq!(
            store.describe(&access, &descriptor.reference).await,
            Err(ArtifactError::Expired)
        );
    }
}
