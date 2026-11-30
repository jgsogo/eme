//! Lifecycle visibility scopes supported by artifacts.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Initial artifact lifecycle scopes.
///
/// Run-scoped artifacts are visible only during their creating run. Conversation
/// artifacts may be reused by later runs belonging to the same principal and
/// conversation. Persistent cross-conversation sharing is intentionally not
/// supported by this first implementation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum ArtifactScope {
    Run { run_id: Uuid },
    Conversation { conversation_id: String },
}

