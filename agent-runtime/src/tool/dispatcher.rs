//! Interface for resolving tool metadata and dispatching executions.

use crate::{ToolContext, ToolDefinition, ToolError};
use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

/// Executes tools requested by the model.
#[async_trait]
pub trait ToolDispatcher: Send + Sync {
    fn definition(&self, name: &str) -> Option<ToolDefinition>;

    /// Returns a tool-specific timeout override, if one is configured.
    fn timeout(&self, _name: &str) -> Option<Duration> {
        None
    }
    async fn execute(
        &self,
        context: &ToolContext,
        name: &str,
        arguments: Value,
    ) -> Result<String, ToolError>;
}
