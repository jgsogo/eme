//! Input required to create an external provider connection.
use crate::UserId;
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
