//! Pending OAuth authorization state that must be persisted before redirect.

use crate::UserId;
use chrono::{DateTime, Utc};

pub struct NewExternalAuthorization {
    pub user_id: UserId,
    pub provider: String,
    pub state: String,
    pub pkce_verifier: String,
    pub requested_scopes: Vec<String>,
    pub expires_at: DateTime<Utc>,
}
