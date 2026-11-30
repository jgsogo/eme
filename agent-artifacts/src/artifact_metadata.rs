//! Metadata retained independently of an artifact payload.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{ArtifactProvenance, ArtifactScope, ArtifactValidation};

/// Metadata retained independently of the artifact payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactMetadata {
    pub type_id: String,
    pub schema_version: u32,
    pub revision: u64,
    pub description: String,
    pub owner_id: String,
    pub scope: ArtifactScope,
    pub provenance: ArtifactProvenance,
    pub validation: ArtifactValidation,
    pub created_at: DateTime<Utc>,
    /// Optional retention deadline. Expired artifacts cannot be resolved.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

