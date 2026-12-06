//! CheckpointRecovery type.

use super::*;

#[derive(Debug, Clone)]
pub enum CheckpointRecovery {
    Resume(RecoveredExecution),
    RequiresIntervention {
        run_id: Uuid,
        checkpoint_revision: u64,
        pending_tool_calls: Vec<PendingToolCall>,
    },
}
