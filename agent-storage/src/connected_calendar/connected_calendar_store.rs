//! ConnectedCalendarStore domain type.

use super::*;

#[async_trait]
pub trait ConnectedCalendarStore: Send + Sync {
    async fn sync_discovered(
        &self,
        pub(super) owner: UserId,
        pub(super) connection: ExternalConnectionId,
        pub(super) calendars: Vec<DiscoveredCalendar>,
    ) -> Result<Vec<ConnectedCalendar>, ConnectedCalendarStorageError>;
    async fn list_for_connection(
        &self,
        pub(super) owner: UserId,
        pub(super) connection: ExternalConnectionId,
    ) -> Result<Vec<ConnectedCalendar>, ConnectedCalendarStorageError>;
    /// Resolve a selected calendar by its internal EME identifier.
    /// Only calendars backed by an active provider connection are returned.
    async fn get_selected(
        &self,
        pub(super) id: ConnectedCalendarId,
    ) -> Result<Option<ConnectedCalendar>, ConnectedCalendarStorageError>;
    async fn update(
        &self,
        pub(super) owner: UserId,
        pub(super) id: ConnectedCalendarId,
        pub(super) selected: Option<bool>,
        pub(super) access_mode: Option<CalendarAccessMode>,
    ) -> Result<ConnectedCalendar, ConnectedCalendarStorageError>;
    async fn share_with_family(
        &self,
        pub(super) owner: UserId,
        pub(super) id: ConnectedCalendarId,
        pub(super) family_id: FamilyId,
        pub(super) access: CalendarFamilyAccess,
    ) -> Result<ConnectedCalendar, ConnectedCalendarStorageError>;
    async fn unshare_from_family(
        &self,
        pub(super) owner: UserId,
        pub(super) id: ConnectedCalendarId,
    ) -> Result<ConnectedCalendar, ConnectedCalendarStorageError>;
}
