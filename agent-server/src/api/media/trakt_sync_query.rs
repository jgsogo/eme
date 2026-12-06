//! TraktSyncQuery API type.

use super::*;

#[derive(Debug, Deserialize)]
pub struct TraktSyncQuery {
    pub family_id: Option<String>,
}
