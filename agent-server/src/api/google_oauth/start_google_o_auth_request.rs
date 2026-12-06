//! StartGoogleOAuthRequest API type.

use super::*;

#[derive(Deserialize)]
struct StartGoogleOAuthRequest {
    pub(super) access: RequestedAccess,
}
