//! Calendar metadata discovered from the external provider.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredCalendar {
    pub provider_calendar_id: String,
    pub display_name: Option<String>,
    pub time_zone: Option<String>,
    pub provider_access_role: Option<String>,
}
