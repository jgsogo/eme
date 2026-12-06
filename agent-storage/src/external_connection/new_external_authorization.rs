//! Pending OAuth authorization state that must be persisted before redirect.
use crate::UserId;
use chrono::{DateTime, Utc};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalConnection {
    pub id: ExternalConnectionId,
    pub owner_id: UserId,
    pub provider: String,
    pub provider_subject: String,
    pub display_email: Option<String>,
    /// Never include ciphertext in serialized API responses.
    #[serde(skip)]
    pub encrypted_refresh_token: Vec<u8>,
    pub granted_scopes: Vec<String>,
    pub status: ExternalConnectionStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}
pub struct NewExternalConnection {
    pub owner_id: UserId,
    pub provider: String,
    pub provider_subject: String,
    pub display_email: Option<String>,
    pub refresh_token: String,
    pub granted_scopes: Vec<String>,
}
pub struct NewExternalAuthorization {
    pub user_id: UserId,
    pub provider: String,
    pub state: String,
    pub pkce_verifier: String,
    pub requested_scopes: Vec<String>,
    pub expires_at: DateTime<Utc>,
}
