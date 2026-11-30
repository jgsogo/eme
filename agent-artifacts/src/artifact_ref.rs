//! Stable, typed reference to one immutable artifact revision.

use serde::{Deserialize, Serialize};

use super::ArtifactId;

/// Stable, serializable reference to one immutable artifact revision.
///
/// The reference is safe to include in model context or tool arguments, but
/// possession of it does not grant access to the underlying value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    pub id: ArtifactId,
    pub type_id: String,
    pub schema_version: u32,
    pub revision: u64,
}

