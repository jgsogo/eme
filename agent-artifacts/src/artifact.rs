//! Complete immutable artifact values and their derived references.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ArtifactDescriptor, ArtifactId, ArtifactMetadata, ArtifactRef};

/// Complete artifact value returned only after access has been checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    pub id: ArtifactId,
    pub metadata: ArtifactMetadata,
    pub value: Value,
}

impl Artifact {
    pub fn reference(&self) -> ArtifactRef {
        ArtifactRef {
            id: self.id,
            type_id: self.metadata.type_id.clone(),
            schema_version: self.metadata.schema_version,
            revision: self.metadata.revision,
        }
    }

    /// Build a bounded, payload-free description suitable for model context.
    pub fn descriptor(&self) -> ArtifactDescriptor {
        ArtifactDescriptor {
            reference: self.reference(),
            description: self.metadata.description.clone(),
            validation: self.metadata.validation,
            created_at: self.metadata.created_at,
            expires_at: self.metadata.expires_at.clone(),
        }
    }
}

