//! SearchQuery API type.

use super::*;

#[derive(Deserialize)]
struct SearchQuery {
    pub(super) q: Option<String>,
    pub(super) family_id: Option<String>,
}
