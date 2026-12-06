//! Persisted provider connection metadata and encrypted credentials.
use crate::UserId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

impl ExternalConnectionStatus {
    fn parse(s: &str) -> Result<Self, ExternalConnectionStorageError> {
        match s {
            "active" => Ok(Self::Active),
            "broken" => Ok(Self::Broken),
            "revoked" => Ok(Self::Revoked),
            _ => Err(ExternalConnectionStorageError::Backend(format!(
                "invalid connection status: {s}"
            ))),
        }
    }
}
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
