//! RunListQuery API type.

use super::*;

#[derive(Deserialize)]
struct RunListQuery {
    pub(super) offset: Option<u64>,
    pub(super) limit: Option<u64>,
}
