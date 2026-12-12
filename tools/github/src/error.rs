//! Errors returned by GitHub authentication and API operations.

#[derive(Debug, thiserror::Error)]
pub enum GitHubError {
    #[error("invalid GitHub App configuration: {0}")]
    Configuration(String),
    #[error("could not sign GitHub App JWT: {0}")]
    Signing(String),
    #[error("GitHub request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("GitHub returned HTTP {status}: {message}")]
    Api { status: u16, message: String },
    #[error("invalid GitHub response: {0}")]
    Response(#[from] serde_json::Error),
}
