//! TraktProfileRequest API type.

use super::*;

#[derive(Debug, Deserialize)]
pub struct TraktProfileRequest {
    pub family_id: Option<String>,
}
