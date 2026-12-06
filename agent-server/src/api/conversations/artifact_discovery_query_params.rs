//! ArtifactDiscoveryQueryParams API type.

use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct ArtifactDiscoveryQueryParams {
    pub(super) limit: Option<usize>,
    pub(super) cursor: Option<String>,
    #[serde(rename = "type")]
    pub(super) type_id: Option<String>,
    pub(super) created_after: Option<String>,
    pub(super) created_before: Option<String>,
}
