//! ShareCalendarWithFamilyRequest API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct ShareCalendarWithFamilyRequest {
    pub(super) family_id: String,
    pub(super) access: CalendarFamilyAccess,
}
