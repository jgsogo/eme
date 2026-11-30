//! Execution results and runtime events returned by a run executor.

use super::ExecutionOutcome;
use agent_artifacts::Artifact;
use agent_runtime::{Message, RunEvent as RuntimeEvent};

/// Runtime outcome and the events emitted while executing it.
#[derive(Debug, Clone)]
pub struct ExecutionReport {
    pub outcome: ExecutionOutcome,
    pub runtime_events: Vec<RuntimeEvent>,
    /// Complete model-visible history after execution, when supported.
    pub messages: Option<Vec<Message>>,
    /// Authorized, validated artifact payloads for trusted host-side consumers.
    /// These are transient run outputs and are never added to model context.
    pub artifacts: Vec<Artifact>,
}
