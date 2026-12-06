//! ShoppingRangeQuery API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct ShoppingRangeQuery {
    pub(super) family_id: Option<String>,
    pub(super) start_date: Option<NaiveDate>,
    pub(super) end_date: Option<NaiveDate>,
}
