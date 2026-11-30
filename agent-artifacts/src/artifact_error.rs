//! Typed failures returned by artifact storage and resolution.

use thiserror::Error;

/// Errors returned by artifact storage and resolution.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ArtifactError {
    #[error("artifact was not found")]
    NotFound,
    #[error("artifact access is not permitted")]
    AccessDenied,
    #[error("artifact reference type does not match the stored artifact")]
    TypeMismatch,
    #[error("artifact schema version does not match the stored artifact")]
    SchemaVersionMismatch,
    #[error("artifact reference revision does not match the stored artifact")]
    RevisionMismatch,
    #[error("artifact scope does not match the current execution context")]
    InvalidScope,
    #[error("artifact has expired")]
    Expired,
    #[error("artifact metadata is invalid: {0}")]
    InvalidMetadata(String),
    #[error(
        "artifact payload is too large: {actual_bytes} bytes exceeds the configured {max_bytes}-byte limit"
    )]
    PayloadTooLarge {
        max_bytes: usize,
        actual_bytes: usize,
    },
    #[error("artifact store lock is unavailable")]
    StoreUnavailable,
}

