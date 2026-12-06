//! ArtifactDiscoveryCursor API type.

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ArtifactDiscoveryCursor {
    pub(super) version: u8,
    pub(super) principal_fingerprint: String,
    pub(super) conversation_id: String,
    pub(super) type_id: Option<String>,
    pub(super) created_after: Option<DateTime<Utc>>,
    pub(super) created_before: Option<DateTime<Utc>>,
    pub(super) position: ArtifactPagePosition,
}
