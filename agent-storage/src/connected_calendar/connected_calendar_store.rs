//! Persistence contract for discovered and selected calendars.

use async_trait::async_trait;

use crate::{ExternalConnectionId, FamilyId, UserId};

use super::{
    CalendarAccessMode, CalendarFamilyAccess, ConnectedCalendar, ConnectedCalendarId,
    ConnectedCalendarStorageError, DiscoveredCalendar,
};

#[async_trait]
pub trait ConnectedCalendarStore: Send + Sync {
    async fn sync_discovered(
        &self,
        owner: UserId,
        connection: ExternalConnectionId,
        calendars: Vec<DiscoveredCalendar>,
    ) -> Result<Vec<ConnectedCalendar>, ConnectedCalendarStorageError>;

    async fn list_for_connection(
        &self,
        owner: UserId,
        connection: ExternalConnectionId,
    ) -> Result<Vec<ConnectedCalendar>, ConnectedCalendarStorageError>;

    /// Resolve a selected calendar by its internal EME identifier.
    /// Only calendars backed by an active provider connection are returned.
    async fn get_selected(
        &self,
        id: ConnectedCalendarId,
    ) -> Result<Option<ConnectedCalendar>, ConnectedCalendarStorageError>;

    async fn update(
        &self,
        owner: UserId,
        id: ConnectedCalendarId,
        selected: Option<bool>,
        access_mode: Option<CalendarAccessMode>,
    ) -> Result<ConnectedCalendar, ConnectedCalendarStorageError>;

    async fn share_with_family(
        &self,
        owner: UserId,
        id: ConnectedCalendarId,
        family_id: FamilyId,
        access: CalendarFamilyAccess,
    ) -> Result<ConnectedCalendar, ConnectedCalendarStorageError>;

    async fn unshare_from_family(
        &self,
        owner: UserId,
        id: ConnectedCalendarId,
    ) -> Result<ConnectedCalendar, ConnectedCalendarStorageError>;
}
