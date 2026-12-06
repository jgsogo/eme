//! ConsumedExternalAuthorization domain type.

use super::*;

pub struct ConsumedExternalAuthorization {
    pub id: Uuid,
    pub user_id: UserId,
    pub provider: String,
    pub pkce_verifier: String,
    pub requested_scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
}
