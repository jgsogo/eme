//! Verified account identity returned by Google's OpenID Connect user-info endpoint.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct GoogleUserInfo {
    pub sub: String,
    pub email: String,
    pub email_verified: bool,
}
