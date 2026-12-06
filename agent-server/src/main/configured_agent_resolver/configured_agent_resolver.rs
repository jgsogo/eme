//! ConfiguredAgentResolver type.

use super::*;
use notes_tools::NotesStore;

/// Resolves configured agent names into concrete runtime instances.
pub(super) struct ConfiguredAgentResolver {
    pub(super) agents: Arc<AgentRegistry>,
    pub(super) models: Arc<ModelRegistry>,
    pub(super) tools: Arc<ToolRegistry>,
    pub(super) notes: NotesStore,
    pub(super) books: BookStore,
    pub(super) artifact_store: Arc<SqliteArtifactStore>,
}
