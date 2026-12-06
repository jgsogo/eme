//! CatalogueSearchQuery API type.

use super::*;

#[derive(Deserialize)]
struct CatalogueSearchQuery { pub(super) q: String }
