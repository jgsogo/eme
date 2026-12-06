//! Errors returned by Google OAuth operations.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum GoogleOAuthError {
    #[error("invalid Google OAuth configuration: {0}")]
    Configuration(String),
    #[error("Google OAuth request failed: {0}")]
    Request(String),
}
