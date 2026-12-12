//! Minimal structured audit events for GitHub agent operations.

use agent_runtime::ToolContext;

pub(crate) fn record(
    context: &ToolContext,
    user_id: &str,
    repository: &str,
    operation: &'static str,
    write: bool,
) {
    tracing::info!(
        audit_event = "github_agent_operation",
        user_id,
        agent_id = context.agent_id.as_deref().unwrap_or("unknown"),
        repository,
        operation,
        write,
        "GitHub agent operation completed"
    );
}
