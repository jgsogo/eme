//! Create an issue only after the trusted provider grants repository write access.

use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::{GitHubRuntimeConfig, audit};

pub(crate) struct GitHubIssueCreate {
    runtime: Option<GitHubRuntimeConfig>,
}

impl GitHubIssueCreate {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubIssueCreate {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ToolError::Configuration("GitHub integration is not configured".into())
        })?;
        let user_id = context.user_id.as_deref().ok_or_else(|| {
            ToolError::Configuration("GitHub requires an authenticated EME user".into())
        })?;
        let repository = arguments
            .get("repository")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| ToolError::Execution("missing required 'repository'".into()))?;
        let title = arguments
            .get("title")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| ToolError::Execution("missing required 'title'".into()))?;
        if !valid_repository(repository) {
            return Err(ToolError::Execution("repository must be owner/name".into()));
        }
        let body = arguments.get("body").and_then(Value::as_str).unwrap_or("");
        // The provider checks both the selected repository and its EME write policy.
        let client = runtime
            .client_for_repository(user_id, repository, true)
            .await
            .map_err(execution)?;
        let issue: Value = client
            .post(
                &format!("/repos/{repository}/issues"),
                json!({"title":title,"body":body}),
            )
            .await
            .map_err(execution)?;
        audit::record(context, user_id, repository, "issue.create", true);
        Ok(json!({"repository":repository,"issue":issue}).to_string())
    }
}

fn valid_repository(value: &str) -> bool {
    let mut parts = value.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(owner), Some(repo), None)
            if !owner.is_empty()
                && !repo.is_empty()
                && owner.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && repo.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    )
}

fn execution(error: crate::GitHubError) -> ToolError {
    ToolError::Execution(error.to_string())
}
