//! StartGoogleOAuthResponse API type.

use super::*;

#[derive(Serialize)]
pub(super) struct StartGoogleOAuthResponse {
    pub(super) authorization_url: String,
    pub(super) expires_in_seconds: u64,
}
