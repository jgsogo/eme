//! One-time authorization state consumed by the OAuth callback.
use crate::UserId;
use chrono::{DateTime, Utc};
use uuid::Uuid;

pub struct ConsumedExternalAuthorization {
    pub id: Uuid,
    pub user_id: UserId,
    pub provider: String,
    pub pkce_verifier: String,
    pub requested_scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
}
