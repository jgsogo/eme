//! ArtifactDiscoveryPageResponse API type.

use super::*;

#[derive(Serialize)]
struct ArtifactDiscoveryPageResponse {
    pub(super) artifacts: Vec<ArtifactDescriptor>,
    pub(super) next_cursor: Option<String>,
}
