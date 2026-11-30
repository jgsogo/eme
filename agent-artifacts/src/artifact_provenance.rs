//! Origin and parent relationships for an artifact value.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::ArtifactRef;

/// Records how an artifact was produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactProvenance {
    /// Tool or runtime operation that produced the artifact.
    pub source: String,
    pub run_id: Option<Uuid>,
    /// Inputs from which this artifact was derived.
    #[serde(default)]
    pub parents: Vec<ArtifactRef>,
}
