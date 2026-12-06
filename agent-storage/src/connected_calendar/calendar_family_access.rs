//! Access level granted when a calendar is shared with a family.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarFamilyAccess {
    Viewer,
    Contributor,
}
