//! Values that the server must persist for a pending authorization attempt.
//!
//! Treat `state` and `pkce_verifier` as secrets. Never log or send them to
//! the browser except for the authorization URL containing the state value.

use url::Url;

pub struct PendingAuthorization {
    pub authorization_url: Url,
    pub state: String,
    pub pkce_verifier: String,
}
