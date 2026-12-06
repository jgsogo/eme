//! StartGoogleOAuthResponse API type.

use super::*;

#[derive(Serialize)]
struct StartGoogleOAuthResponse {
    pub(super) authorization_url: String,
    pub(super) expires_in_seconds: u64,
}
