//! TraktProfileRequest API type.

use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct TraktProfileRequest {
    pub family_id: Option<String>,
}
