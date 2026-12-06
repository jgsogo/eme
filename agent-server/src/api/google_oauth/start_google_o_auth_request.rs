//! StartGoogleOAuthRequest API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct StartGoogleOAuthRequest {
    pub(super) access: RequestedAccess,
}
