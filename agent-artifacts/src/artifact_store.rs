//! Backend-independent asynchronous artifact storage contract.

use async_trait::async_trait;

use super::{
    Artifact, ArtifactAccessContext, ArtifactDescriptor, ArtifactError, ArtifactPage,
    ArtifactPageQuery, ArtifactRef, ArtifactScope, NewArtifact,
};

/// Storage contract used by the runtime. Implementations must enforce access
/// checks on every read; artifact IDs must never be treated as bearer tokens.
#[async_trait]
pub trait ArtifactStore: Send + Sync {
    async fn create(
        &self,
        access: &ArtifactAccessContext,
        artifact: NewArtifact,
    ) -> Result<ArtifactDescriptor, ArtifactError>;

    async fn get(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<Artifact, ArtifactError>;

    /// Resolve only the payload-free descriptor, without loading the value.
    async fn describe(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError>;

    /// List payload-free descriptors in one explicitly authorized scope.
    async fn list_scope(
        &self,
        access: &ArtifactAccessContext,
        scope: &ArtifactScope,
        query: &ArtifactPageQuery,
    ) -> Result<ArtifactPage, ArtifactError>;

    /// Grant read-only access to an exact artifact revision in the current
    /// recipient conversation. The source artifact's own expiry is preserved.
    async fn grant(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError>;

    /// Resolve an artifact through a grant addressed to the current conversation.
    async fn get_delegated(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<Artifact, ArtifactError>;

    /// Resolve a payload-free descriptor through a conversation grant.
    async fn describe_delegated(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<ArtifactDescriptor, ArtifactError>;

    /// Revoke a grant from the current conversation. Missing grants are a no-op.
    async fn revoke(
        &self,
        access: &ArtifactAccessContext,
        reference: &ArtifactRef,
    ) -> Result<(), ArtifactError>;
}
