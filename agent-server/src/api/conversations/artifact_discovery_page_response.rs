//! ArtifactDiscoveryPageResponse API type.

use super::*;

#[derive(Serialize)]
pub(super) struct ArtifactDiscoveryPageResponse {
    pub(super) artifacts: Vec<ArtifactDescriptor>,
    pub(super) next_cursor: Option<String>,
}
