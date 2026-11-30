//! Runtime engine for executing individual AI agents.
//!
//! The crate owns the agent execution loop: it prepares model requests, processes
//! model turns, dispatches tool calls, enforces authorization policies, and
//! records lifecycle events. It also defines the contracts that connect model
//! adapters, tools, and the host application.
//!
//! The runtime deliberately does not own provider-specific APIs, durable
//! conversation storage, scheduling, or service-level orchestration. Those
//! concerns belong to the model, persistence, and service crates respectively;
//! this crate focuses on executing one agent run with trusted host context.

mod agent;
mod agent_registry;
mod artifact;
mod checkpoint;
mod checkpoint_recovery;
mod error;
mod evaluation;
mod model;
mod policy;
mod runtime;
mod tool;
mod types;

pub use agent::AgentDefinition;
pub use agent_models::{ModelError, ModelFailureCategory};
pub use agent_registry::AgentRegistry;
pub use artifact::{
    Artifact, ArtifactAccess, ArtifactAccessContext, ArtifactDescriptor, ArtifactError, ArtifactId,
    ArtifactInspection, ArtifactMetadata, ArtifactProvenance, ArtifactRef, ArtifactScope,
    ArtifactStore, ArtifactValidation, DEFAULT_MAX_ARTIFACT_PAYLOAD_BYTES, InMemoryArtifactStore,
    NewArtifact,
};
pub use checkpoint::{CheckpointAccess, CheckpointSink, RuntimeCheckpoint};
pub use checkpoint_recovery::{
    AFTER_TOOL_RESULT_BOUNDARY, CheckpointRecovery, CheckpointRecoveryError, PendingToolCall,
    RUNTIME_CHECKPOINT_SCHEMA_VERSION, RecoveredExecution, inspect_checkpoint,
};
pub use error::{ErrorCategory, RuntimeError};
pub(crate) use model::FixedModelRouter;
pub use model::{
    AgentModel, ModelAdapter, ModelRouter, ModelRoutingEvent, ModelRoutingEventSink,
    RoutedModelTurn,
};
pub use policy::{AllowListPolicy, Authorization, AuthorizationError, PolicyEngine};
pub use runtime::{
    AgentRuntime, CancellationToken, CollectingEventSink, EventSink, RunEvent, RunEventKind,
    RunFailure, RunResult, RunStatus,
};
pub use tool::{
    FamilyContext, FamilyMemberContext, Tool, ToolContext, ToolDispatcher, ToolError, ToolRegistry,
};
pub use types::{Agent, Message, ModelRequest, ModelTurn, ToolCall, ToolDefinition};
