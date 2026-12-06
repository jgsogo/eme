//! TaskExecutionQuery API type.

use super::*;

#[derive(Deserialize)]
struct TaskExecutionQuery {
    pub(super) limit: Option<u64>,
}
