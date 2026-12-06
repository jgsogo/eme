//! LibrarySelection API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct LibrarySelection {
    pub(super) library_ids: Vec<String>,
}
