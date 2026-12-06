//! Trusted, scoped artifact capability injected into tool execution contexts.

use std::sync::Arc;

use agent_artifacts::{
    Artifact, ArtifactAccessContext, ArtifactDescriptor, ArtifactError, ArtifactInspection,
    ArtifactRef, ArtifactStore, NewArtifact,
};

/// Scoped artifact access capability injected by the runtime into tool context.
///
/// Tools can resolve or create artifacts through this handle, but cannot obtain
/// the underlying store or choose the authenticated principal themselves.
#[derive(Clone)]
pub struct ArtifactAccess {
    store: Arc<dyn ArtifactStore>,
    context: ArtifactAccessContext,
}

impl ArtifactAccess {
    pub(crate) fn new(store: Arc<dyn ArtifactStore>, context: ArtifactAccessContext) -> Self {
        Self { store, context }
    }

    pub async fn get(&self, reference: &ArtifactRef) -> Result<Artifact, ArtifactError> {
        match self.store.get(&self.context, reference).await {
            Err(ArtifactError::InvalidScope) => {
                self.store.get_delegated(&self.context, reference).await
            }
            result => result,
        }
    }

    /// Grant a child-produced artifact to this access context's conversation.
    /// This capability is used by trusted delegation code, never by model input.
    pub async fn grant(
        &self,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        self.store.grant(&self.context, reference).await
    }

    /// Revoke a delegated artifact from this conversation.
    pub async fn revoke(&self, reference: &ArtifactRef) -> Result<(), ArtifactError> {
        self.store.revoke(&self.context, reference).await
    }

    pub async fn create(&self, artifact: NewArtifact) -> Result<ArtifactDescriptor, ArtifactError> {
        self.store.create(&self.context, artifact).await
    }

    /// Return a bounded payload preview after re-checking the trusted access context.
    pub async fn inspect(
        &self,
        reference: &ArtifactRef,
    ) -> Result<ArtifactInspection, ArtifactError> {
        let artifact = self.get(reference).await?;
        Ok(ArtifactInspection::from_artifact(&artifact))
    }

    /// Resolve an authorized descriptor without retrieving the artifact payload.
    pub async fn describe(
        &self,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError> {
        match self.store.describe(&self.context, reference).await {
            Err(ArtifactError::InvalidScope) => {
                self.store
                    .describe_delegated(&self.context, reference)
                    .await
            }
            result => result,
        }
    }
}

impl std::fmt::Debug for ArtifactAccess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ArtifactAccess")
            .field("context", &self.context)
            .finish_non_exhaustive()
    }
}

impl PartialEq for ArtifactAccess {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.store, &other.store) && self.context == other.context
    }
}

impl Eq for ArtifactAccess {}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_artifacts::{
        ArtifactProvenance, ArtifactScope, ArtifactValidation, InMemoryArtifactStore,
    };
    use serde_json::json;
    use uuid::Uuid;

    #[tokio::test]
    async fn inspection_requires_authorized_access_and_returns_bounded_preview() {
        let store = Arc::new(InMemoryArtifactStore::new());
        let context = ArtifactAccessContext {
            principal_id: "user-1".into(),
            conversation_id: Some("conversation-1".into()),
            run_id: Some(Uuid::from_u128(1)),
        };
        let descriptor = store.create(&context, NewArtifact {
            type_id: "test.value".into(),
            schema_version: 1,
            description: "Test artifact".into(),
            scope: ArtifactScope::Conversation { conversation_id: "conversation-1".into() },
            provenance: ArtifactProvenance { source: "test".into(), run_id: Some(Uuid::from_u128(1)), parents: vec![] },
            validation: ArtifactValidation::Validated,
            expires_at: None,
            value: json!({"title":"A useful result","items":(0..100).map(|i| format!("item-{i}")).collect::<Vec<_>>(),"large":"x".repeat(10_000)}),
        }).await.unwrap();
        let access = ArtifactAccess::new(store.clone(), context.clone());
        let inspected = access.inspect(&descriptor.reference).await.unwrap();
        assert_eq!(inspected.preview["title"], "A useful result");
        assert!(serde_json::to_vec(&inspected.preview).unwrap().len() <= 4096 + 128);
        let denied = ArtifactAccess::new(
            store,
            ArtifactAccessContext {
                principal_id: "other".into(),
                ..context
            },
        )
        .inspect(&descriptor.reference)
        .await;
        assert_eq!(denied, Err(ArtifactError::AccessDenied));
    }
}
