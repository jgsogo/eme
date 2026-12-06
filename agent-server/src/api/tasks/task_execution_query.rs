//! TaskExecutionQuery API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct TaskExecutionQuery {
    pub(super) limit: Option<u64>,
}
