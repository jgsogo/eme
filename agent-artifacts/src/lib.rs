//! Backend-independent artifact domain and storage contracts for EME.
//!
//! This crate defines immutable typed artifacts, their references and metadata,
//! provenance and validation state, scoped access context, and the asynchronous
//! storage contract. It also provides an in-memory implementation for tests
//! and lightweight deployments.
//!
//! The crate deliberately does not depend on the agent runtime, a database,
//! provider APIs, or server orchestration. Trusted access capabilities belong
//! to `agent-runtime`; durable implementations belong to `agent-storage`;
//! retention scheduling and presentation belong to the host application.

mod artifact;
mod artifact_access_context;
mod artifact_descriptor;
mod artifact_error;
mod artifact_id;
mod artifact_inspection;
mod artifact_metadata;
mod artifact_page;
mod artifact_provenance;
mod artifact_ref;
mod artifact_scope;
mod artifact_store;
mod artifact_validation;
mod in_memory_artifact_store;
mod new_artifact;
mod temporal_validation;

pub use artifact::Artifact;
pub use artifact_access_context::ArtifactAccessContext;
pub use artifact_descriptor::ArtifactDescriptor;
pub use artifact_error::ArtifactError;
pub use artifact_id::ArtifactId;
pub use artifact_inspection::ArtifactInspection;
pub use artifact_metadata::ArtifactMetadata;
pub use artifact_page::{
    ArtifactPage, ArtifactPagePosition, ArtifactPageQuery, MAX_ARTIFACT_PAGE_SIZE,
};
pub use artifact_provenance::ArtifactProvenance;
pub use artifact_ref::ArtifactRef;
pub use artifact_scope::ArtifactScope;
pub use artifact_store::ArtifactStore;
pub use artifact_validation::ArtifactValidation;
pub use in_memory_artifact_store::{DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES, InMemoryArtifactStore};
pub use new_artifact::NewArtifact;
pub use temporal_validation::validate_temporal_reference;

/// Explicit sentinel for temporal metadata that cannot be recovered from legacy artifacts.
pub const TEMPORAL_UNKNOWN_SENTINEL: &str = "unknown";
