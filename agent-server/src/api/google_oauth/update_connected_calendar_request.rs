//! UpdateConnectedCalendarRequest API type.

use super::*;

#[derive(Deserialize)]
struct UpdateConnectedCalendarRequest {
    pub(super) selected: Option<bool>,
    pub(super) access_mode: Option<CalendarAccessMode>,
}
