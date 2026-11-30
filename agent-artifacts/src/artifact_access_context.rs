//! Trusted principal and execution scope supplied by the host.

use uuid::Uuid;

/// Trusted identity and execution scope supplied by the host, never by a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactAccessContext {
    pub principal_id: String,
    pub conversation_id: Option<String>,
    pub run_id: Option<Uuid>,
}

