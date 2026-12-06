//! LibrarySelection API type.

use super::*;

#[derive(Deserialize)]
struct LibrarySelection {
    pub(super) library_ids: Vec<String>,
}
