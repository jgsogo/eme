//! TraktLinkRequest API type.

use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct TraktLinkRequest {
    pub family_id: Option<String>,
    pub profile_id: String,
}
