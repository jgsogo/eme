//! Errors returned by connected-calendar persistence operations.
use thiserror::Error;
#[derive(Debug, Error)]
pub enum ConnectedCalendarStorageError {
    #[error("active external connection was not found")]
    ConnectionNotFound,
    #[error("connected calendar was not found")]
    CalendarNotFound,
    #[error("provider calendar ID must not be empty")]
    EmptyProviderCalendarId,
    #[error("Google account has not granted calendar write scope")]
    InsufficientScopes,
    #[error("calendar must be selected before it can be shared")]
    FamilyShareRequiresSelected,
    #[error("contributor sharing requires owner read/write access")]
    FamilyWriteRequiresOwnerWrite,
    #[error("connected calendar storage backend failed: {0}")]
    Backend(String),
}
