//! Compact domain types returned by the RABEL adapter.

mod availability;
mod catalogue_holdings;
mod catalogue_item;
mod catalogue_search_result;
mod copy_holding;
mod library;

pub use availability::Availability;
pub use catalogue_holdings::CatalogueHoldings;
pub use catalogue_item::CatalogueItem;
pub use catalogue_search_result::CatalogueSearchResult;
pub use copy_holding::CopyHolding;
pub use library::Library;
