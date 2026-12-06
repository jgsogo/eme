//! ConnectedCalendarResponse API type.

use super::*;

#[derive(Serialize)]
pub(super) struct ConnectedCalendarResponse {
    pub(super) id: ConnectedCalendarId,
    pub(super) display_name: Option<String>,
    pub(super) time_zone: Option<String>,
    pub(super) provider_access_role: Option<String>,
    pub(super) selected: bool,
    pub(super) access_mode: CalendarAccessMode,
    pub(super) family_id: Option<FamilyId>,
    pub(super) family_access: Option<CalendarFamilyAccess>,
}
