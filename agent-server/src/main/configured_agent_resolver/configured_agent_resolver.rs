//! ConfiguredAgentResolver type.

use super::*;
use notes_tools::NotesStore;

/// Resolves configured agent names into concrete runtime instances.
pub(crate) struct ConfiguredAgentResolver {
    pub(crate) agents: Arc<AgentRegistry>,
    pub(super) models: Arc<ModelRegistry>,
    pub(super) tools: Arc<ToolRegistry>,
    pub(crate) notes: NotesStore,
    pub(crate) books: BookStore,
    pub(crate) artifact_store: Arc<SqliteArtifactStore>,
}
