//! CheckpointRecoveryError type.

use super::*;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CheckpointRecoveryError {
    #[error("checkpoint revision must be greater than zero")]
    InvalidRevision,
    #[error("unsupported runtime checkpoint schema version {0}")]
    UnsupportedSchemaVersion(u32),
    #[error("unsupported runtime checkpoint boundary: {0}")]
    UnsupportedBoundary(String),
    #[error("invalid checkpoint payload: {0}")]
    InvalidPayload(String),
    #[error("checkpoint iteration must be greater than zero")]
    InvalidIteration,
    #[error("checkpoint contains duplicate tool call id: {0}")]
    DuplicateToolCall(String),
    #[error("checkpoint contains a tool result without a matching call: {0}")]
    UnknownToolResult(String),
    #[error("checkpoint contains multiple results for tool call: {0}")]
    DuplicateToolResult(String),
    #[error("tool result name does not match its call for id: {0}")]
    ToolNameMismatch(String),
}
