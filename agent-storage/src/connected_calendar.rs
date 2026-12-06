//! Persistence for calendars discovered through external provider connections.

mod calendar_access_mode;
mod calendar_family_access;
mod connected_calendar;
mod connected_calendar_id;
mod connected_calendar_storage_error;
mod connected_calendar_store;
mod discovered_calendar;
mod sqlite_connected_calendar_store;

use crate::{ExternalConnectionId, FamilyId, UserId};
use async_trait::async_trait;
pub use calendar_access_mode::CalendarAccessMode;
pub use calendar_family_access::CalendarFamilyAccess;
pub use connected_calendar::ConnectedCalendar;
pub use connected_calendar_id::ConnectedCalendarId;
pub use connected_calendar_storage_error::ConnectedCalendarStorageError;
pub use connected_calendar_store::ConnectedCalendarStore;
pub use discovered_calendar::DiscoveredCalendar;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
pub use sqlite_connected_calendar_store::SqliteConnectedCalendarStore;
use std::{path::Path, str::FromStr};
use thiserror::Error;
use uuid::Uuid;


