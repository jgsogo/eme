//! Persisted EME calendar selection and sharing configuration.

use crate::{ExternalConnectionId, FamilyId, UserId};
use serde::{Deserialize, Serialize};

use super::{CalendarAccessMode, CalendarFamilyAccess, ConnectedCalendarId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedCalendar {
    pub id: ConnectedCalendarId,
    pub owner_id: UserId,
    pub connection_id: ExternalConnectionId,
    /// Provider IDs are server-side routing details, never part of HTTP responses.
    #[serde(skip_serializing)]
    pub provider_calendar_id: String,
    pub display_name: Option<String>,
    pub time_zone: Option<String>,
    pub provider_access_role: Option<String>,
    pub selected: bool,
    pub access_mode: CalendarAccessMode,
    pub family_id: Option<FamilyId>,
    pub family_access: Option<CalendarFamilyAccess>,
}
