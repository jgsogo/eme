//! ConnectedGoogleAccount API type.

use super::*;

#[derive(Serialize)]
pub(super) struct ConnectedGoogleAccount {
    pub(super) id: ExternalConnectionId,
    pub(super) email: Option<String>,
    pub(super) scopes: Vec<String>,
    pub(super) gmail_access: Option<String>,
    pub(super) status: ExternalConnectionStatus,
    pub(super) updated_at: chrono::DateTime<Utc>,
}
