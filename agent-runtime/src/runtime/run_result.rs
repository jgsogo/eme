//! Successful or stopped run outcome and its accumulated conversation trace.

use super::{RunEvent, RunStatus};
use crate::Message;
use agent_artifacts::Artifact;
use uuid::Uuid;

pub struct RunResult {
    pub run_id: Uuid,
    pub status: RunStatus,
    pub response: Option<String>,
    /// Authorized artifact payloads resolved for trusted host-side presentation.
    /// These values are never added to model context by the runtime.
    pub artifacts: Vec<Artifact>,
    pub messages: Vec<Message>,
    pub iterations: usize,
    pub events: Vec<RunEvent>,
}
