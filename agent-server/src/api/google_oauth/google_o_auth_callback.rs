//! GoogleOAuthCallback API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct GoogleOAuthCallback {
    pub(super) code: Option<String>,
    pub(super) state: String,
    pub(super) error: Option<String>,
}
