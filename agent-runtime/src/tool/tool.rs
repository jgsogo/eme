//! Executable tool contract implemented by integration crates.

use super::ToolError;
use crate::ToolContext;
use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

/// An executable tool.
#[async_trait]
pub trait Tool: Send + Sync {
    /// Optional per-tool execution timeout. When absent, the runtime default applies.
    fn timeout(&self) -> Option<Duration> {
        None
    }

    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError>;
}
