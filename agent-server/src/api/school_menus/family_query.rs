//! FamilyQuery API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct FamilyQuery {
    pub(super) family_id: Option<String>,
    pub(super) from: Option<NaiveDate>,
    pub(super) to: Option<NaiveDate>,
}
