//! TraktSyncQuery API type.

use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct TraktSyncQuery {
    pub family_id: Option<String>,
}
