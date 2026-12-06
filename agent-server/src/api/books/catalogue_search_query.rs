//! CatalogueSearchQuery API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct CatalogueSearchQuery { pub(super) q: String }
