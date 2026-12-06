//! Token material returned by Google's token endpoint.
//!
//! Refresh tokens are only returned when Google issues one; callers must keep
//! an existing refresh token when reauthorization omits a replacement.

use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub struct GoogleTokenSet {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in_seconds: Option<u64>,
    pub scopes: Vec<String>,
}
