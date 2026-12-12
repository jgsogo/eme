//! StartGoogleOAuthRequest API type.

use super::*;

#[derive(Clone, Copy, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(super) enum RequestedService {
    #[default]
    Calendar,
    Gmail,
}

#[derive(Deserialize)]
pub(super) struct StartGoogleOAuthRequest {
    pub(super) access: RequestedAccess,
    #[serde(default)]
    pub(super) service: RequestedService,
}
