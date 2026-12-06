//! RecoveredExecution type.

use super::*;

#[derive(Debug, Clone)]
pub struct RecoveredExecution {
    pub run_id: Uuid,
    pub checkpoint_revision: u64,
    pub iteration: usize,
    pub messages: Vec<crate::Message>,
}
