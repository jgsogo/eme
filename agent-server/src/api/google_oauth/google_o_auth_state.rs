//! GoogleOAuthState API type.

use super::*;

#[derive(Clone)]
pub struct GoogleOAuthState {
    pub(super) config: Option<GoogleOAuthConfig>,
    pub(super) store: Option<SqliteExternalConnectionStore>,
    pub(super) calendar_store: Option<SqliteConnectedCalendarStore>,
    pub(super) token_manager: Arc<GoogleOAuthTokenManager>,
}
