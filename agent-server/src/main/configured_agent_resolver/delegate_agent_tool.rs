//! DelegateAgentTool type.

use super::*;
use std::sync::Weak;

/// Executes a child agent in an isolated conversation using its own tool grants.
pub(super) struct DelegateAgentTool {
    pub(super) agents: Arc<AgentRegistry>,
    pub(super) models: Arc<ModelRegistry>,
    pub(super) tools: Weak<ToolRegistry>,
}
