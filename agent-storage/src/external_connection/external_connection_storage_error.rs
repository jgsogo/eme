//! Errors returned by external-connection persistence operations.
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExternalConnectionStorageError {
    #[error("external connection was not found")]
    NotFound,
    #[error("external connection already exists for this provider account")]
    AlreadyExists,
    #[error("pending authorization was not found")]
    AuthorizationNotFound,
    #[error("pending authorization has expired")]
    AuthorizationExpired,
    #[error("pending authorization has already been consumed")]
    AuthorizationConsumed,
    #[error("authorization provider does not match")]
    ProviderMismatch,
    #[error("required value is empty")]
    EmptyRequiredValue,
    #[error("refresh token must not be empty")]
    EmptyRefreshToken,
    #[error("credential encryption or authentication failed")]
    Encryption,
    #[error("external connection storage backend failed: {0}")]
    Backend(String),
}
