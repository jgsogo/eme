//! ShareCalendarWithFamilyRequest API type.

use super::*;

#[derive(Deserialize)]
struct ShareCalendarWithFamilyRequest {
    pub(super) family_id: String,
    pub(super) access: CalendarFamilyAccess,
}
