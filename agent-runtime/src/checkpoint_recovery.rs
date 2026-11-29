//! Validation and conservative recovery planning for runtime checkpoints.

use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use thiserror::Error;
use uuid::Uuid;

pub const RUNTIME_CHECKPOINT_SCHEMA_VERSION: u32 = 1;
pub const AFTER_TOOL_RESULT_BOUNDARY: &str = "after_tool_result";

#[derive(Debug, Clone)]
pub struct RecoveredExecution {
    pub run_id: Uuid,
    pub checkpoint_revision: u64,
    pub iteration: usize,
    pub messages: Vec<crate::Message>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingToolCall {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub enum CheckpointRecovery {
    Resume(RecoveredExecution),
    RequiresIntervention {
        run_id: Uuid,
        checkpoint_revision: u64,
        pending_tool_calls: Vec<PendingToolCall>,
    },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CheckpointRecoveryError {
    #[error("checkpoint revision must be greater than zero")]
    InvalidRevision,
    #[error("unsupported runtime checkpoint schema version {0}")]
    UnsupportedSchemaVersion(u32),
    #[error("unsupported runtime checkpoint boundary: {0}")]
    UnsupportedBoundary(String),
    #[error("invalid checkpoint payload: {0}")]
    InvalidPayload(String),
    #[error("checkpoint iteration must be greater than zero")]
    InvalidIteration,
    #[error("checkpoint contains duplicate tool call id: {0}")]
    DuplicateToolCall(String),
    #[error("checkpoint contains a tool result without a matching call: {0}")]
    UnknownToolResult(String),
    #[error("checkpoint contains multiple results for tool call: {0}")]
    DuplicateToolResult(String),
    #[error("tool result name does not match its call for id: {0}")]
    ToolNameMismatch(String),
}

/// Validates a stored snapshot and determines whether it is safe to resume.
///
/// A missing tool result is ambiguous: the tool may have performed an external
/// side effect before the process stopped. Such calls are never replayed
/// automatically; recovery instead requires explicit intervention.
pub fn inspect_checkpoint(
    checkpoint: &crate::RuntimeCheckpoint,
) -> Result<CheckpointRecovery, CheckpointRecoveryError> {
    if checkpoint.revision == 0 {
        return Err(CheckpointRecoveryError::InvalidRevision);
    }
    if checkpoint.schema_version != RUNTIME_CHECKPOINT_SCHEMA_VERSION {
        return Err(CheckpointRecoveryError::UnsupportedSchemaVersion(
            checkpoint.schema_version,
        ));
    }
    if checkpoint.boundary != AFTER_TOOL_RESULT_BOUNDARY {
        return Err(CheckpointRecoveryError::UnsupportedBoundary(
            checkpoint.boundary.clone(),
        ));
    }

    #[derive(Deserialize)]
    struct Payload {
        messages: Vec<crate::Message>,
        iteration: usize,
    }

    let payload: Payload = serde_json::from_value(checkpoint.payload.clone())
        .map_err(|error| CheckpointRecoveryError::InvalidPayload(error.to_string()))?;
    if payload.iteration == 0 {
        return Err(CheckpointRecoveryError::InvalidIteration);
    }

    let mut calls = HashMap::<String, String>::new();
    let mut completed = HashSet::<String>::new();
    for message in &payload.messages {
        match message {
            crate::Message::Assistant { tool_calls, .. } => {
                for call in tool_calls {
                    if calls.insert(call.id.clone(), call.name.clone()).is_some() {
                        return Err(CheckpointRecoveryError::DuplicateToolCall(call.id.clone()));
                    }
                }
            }
            crate::Message::Tool {
                tool_call_id, name, ..
            } => {
                let Some(expected_name) = calls.get(tool_call_id) else {
                    return Err(CheckpointRecoveryError::UnknownToolResult(
                        tool_call_id.clone(),
                    ));
                };
                if expected_name != name {
                    return Err(CheckpointRecoveryError::ToolNameMismatch(
                        tool_call_id.clone(),
                    ));
                }
                if !completed.insert(tool_call_id.clone()) {
                    return Err(CheckpointRecoveryError::DuplicateToolResult(
                        tool_call_id.clone(),
                    ));
                }
            }
            crate::Message::User { .. } => {}
        }
    }

    let mut pending_tool_calls = calls
        .into_iter()
        .filter(|(id, _)| !completed.contains(id))
        .map(|(id, name)| PendingToolCall { id, name })
        .collect::<Vec<_>>();
    pending_tool_calls.sort_by(|left, right| left.id.cmp(&right.id));

    if !pending_tool_calls.is_empty() {
        return Ok(CheckpointRecovery::RequiresIntervention {
            run_id: checkpoint.run_id,
            checkpoint_revision: checkpoint.revision,
            pending_tool_calls,
        });
    }

    Ok(CheckpointRecovery::Resume(RecoveredExecution {
        run_id: checkpoint.run_id,
        checkpoint_revision: checkpoint.revision,
        iteration: payload.iteration,
        messages: payload.messages,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Message, RuntimeCheckpoint, ToolCall};
    use chrono::Utc;
    use serde_json::json;

    fn checkpoint(messages: Vec<Message>) -> RuntimeCheckpoint {
        RuntimeCheckpoint {
            run_id: Uuid::new_v4(),
            revision: 3,
            schema_version: RUNTIME_CHECKPOINT_SCHEMA_VERSION,
            boundary: AFTER_TOOL_RESULT_BOUNDARY.into(),
            payload: json!({"messages": messages, "iteration": 2}),
            created_at: Utc::now(),
        }
    }

    fn call(id: &str, name: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: json!({}),
            provider_metadata: None,
        }
    }

    fn assistant(tool_calls: Vec<ToolCall>) -> Message {
        Message::Assistant {
            content: None,
            tool_calls,
            model_id: None,
            generated_at: None,
        }
    }

    fn result(id: &str, name: &str) -> Message {
        Message::Tool {
            tool_call_id: id.into(),
            name: name.into(),
            content: "ok".into(),
            is_error: false,
            provider_metadata: None,
        }
    }

    #[test]
    fn complete_tool_boundary_is_resumable() {
        let checkpoint = checkpoint(vec![
            Message::User {
                content: "hello".into(),
            },
            assistant(vec![call("call-1", "calendar.create_event")]),
            result("call-1", "calendar.create_event"),
        ]);
        let CheckpointRecovery::Resume(recovered) = inspect_checkpoint(&checkpoint).unwrap() else {
            panic!("expected a resumable checkpoint");
        };
        assert_eq!(recovered.run_id, checkpoint.run_id);
        assert_eq!(recovered.checkpoint_revision, 3);
        assert_eq!(recovered.iteration, 2);
        assert_eq!(recovered.messages.len(), 3);
    }

    #[test]
    fn unresolved_tool_call_requires_intervention_instead_of_replay() {
        let checkpoint = checkpoint(vec![
            assistant(vec![
                call("call-1", "calendar.create_event"),
                call("call-2", "email.send"),
            ]),
            result("call-1", "calendar.create_event"),
        ]);
        let recovery = inspect_checkpoint(&checkpoint).unwrap();
        let CheckpointRecovery::RequiresIntervention {
            run_id,
            checkpoint_revision,
            pending_tool_calls,
        } = recovery
        else {
            panic!("expected intervention for unresolved tool call");
        };
        assert_eq!(run_id, checkpoint.run_id);
        assert_eq!(checkpoint_revision, 3);
        assert_eq!(
            pending_tool_calls,
            vec![PendingToolCall {
                id: "call-2".into(),
                name: "email.send".into(),
            }]
        );
    }

    #[test]
    fn unsupported_schema_and_malformed_payload_are_rejected() {
        let mut checkpoint = checkpoint(vec![assistant(vec![])]);
        checkpoint.schema_version = 99;
        assert!(matches!(
            inspect_checkpoint(&checkpoint),
            Err(CheckpointRecoveryError::UnsupportedSchemaVersion(99))
        ));
        checkpoint.schema_version = RUNTIME_CHECKPOINT_SCHEMA_VERSION;
        checkpoint.payload = json!({"messages": "invalid", "iteration": 2});
        assert!(matches!(
            inspect_checkpoint(&checkpoint),
            Err(CheckpointRecoveryError::InvalidPayload(_))
        ));
    }

    #[test]
    fn inconsistent_tool_history_is_rejected() {
        let unknown_result_checkpoint = checkpoint(vec![result("missing", "unknown.tool")]);
        assert!(matches!(
            inspect_checkpoint(&unknown_result_checkpoint),
            Err(CheckpointRecoveryError::UnknownToolResult(id)) if id == "missing"
        ));
        let mismatched_name_checkpoint = checkpoint(vec![
            assistant(vec![call("call-1", "tool.one")]),
            result("call-1", "tool.two"),
        ]);
        assert!(matches!(
            inspect_checkpoint(&mismatched_name_checkpoint),
            Err(CheckpointRecoveryError::ToolNameMismatch(id)) if id == "call-1"
        ));
    }
}
