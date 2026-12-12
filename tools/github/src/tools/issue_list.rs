//! List issues from an authorized GitHub repository.

use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::{GitHubRuntimeConfig, audit};

pub(crate) struct GitHubIssueList {
    runtime: Option<GitHubRuntimeConfig>,
}

impl GitHubIssueList {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubIssueList {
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
        if !valid_repository(repository) {
            return Err(ToolError::Execution("repository must be owner/name".into()));
        }
        let state = arguments
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("open");
        if !["open", "closed", "all"].contains(&state) {
            return Err(ToolError::Execution(
                "state must be open, closed, or all".into(),
            ));
        }
        let limit = arguments
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(30)
            .clamp(1, 100);
        let client = runtime
            .client_for_repository(user_id, repository, false)
            .await
            .map_err(execution)?;
        let response: Vec<Value> = client
            .get(&format!(
                "/repos/{repository}/issues?state={state}&per_page={limit}"
            ))
            .await
            .map_err(execution)?;
        let issues = response
            .into_iter()
            .filter(|item| item.get("pull_request").is_none())
            .collect::<Vec<_>>();
        audit::record(context, user_id, repository, "issue.list", false);
        Ok(json!({"repository":repository,"issues":issues}).to_string())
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
