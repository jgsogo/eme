//! Payload-free artifact information suitable for model context.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{ArtifactRef, ArtifactValidation};

/// Compact artifact information that can be exposed to a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactDescriptor {
    pub reference: ArtifactRef,
    pub description: String,
    pub validation: ArtifactValidation,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

