//! Input accepted when creating a new immutable artifact.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ArtifactProvenance, ArtifactScope, ArtifactValidation};

/// Input for creating a new immutable artifact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewArtifact {
    pub type_id: String,
    pub schema_version: u32,
    pub description: String,
    pub scope: ArtifactScope,
    pub provenance: ArtifactProvenance,
    pub validation: ArtifactValidation,
    /// Optional absolute expiry time. `None` means no automatic expiry.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    pub value: Value,
}

