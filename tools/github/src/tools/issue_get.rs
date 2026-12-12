//! Read an issue after EME policy authorization.
use crate::{GitHubRuntimeConfig, audit};
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

pub(crate) struct GitHubIssueGet {
    runtime: Option<GitHubRuntimeConfig>,
}
impl GitHubIssueGet {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubIssueGet {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ToolError::Configuration("GitHub integration is not configured".into())
        })?;
        let user_id = context.user_id.as_deref().ok_or_else(|| {
            ToolError::Configuration("GitHub requires an authenticated EME user".into())
        })?;
        let repository = required(&arguments, "repository")?;
        let number = arguments
            .get("issue_number")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0)
            .ok_or_else(|| {
                ToolError::Execution("issue_number must be a positive integer".into())
            })?;
        if !valid_repository(repository) {
            return Err(ToolError::Execution("repository must be owner/name".into()));
        }
        let client = runtime
            .client_for_repository(user_id, repository, false)
            .await
            .map_err(execution)?;
        let issue: Value = client
            .get(&format!("/repos/{repository}/issues/{number}"))
            .await
            .map_err(execution)?;
        if issue.get("pull_request").is_some() {
            return Err(ToolError::Execution(
                "the requested number is a pull request, not an issue".into(),
            ));
        }
        audit::record(context, user_id, repository, "issue.get", false);
        Ok(json!({"repository":repository,"issue":issue}).to_string())
    }
}
fn required<'a>(v: &'a Value, k: &str) -> Result<&'a str, ToolError> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ToolError::Execution(format!("missing required '{k}'")))
}
fn valid_repository(v: &str) -> bool {
    let mut p = v.split('/');
    matches!((p.next(),p.next(),p.next()),(Some(a),Some(b),None) if !a.is_empty()&&!b.is_empty()&&a.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-')&&b.bytes().all(|c|c.is_ascii_alphanumeric()||b"-_.".contains(&c)))
}
fn execution(e: crate::GitHubError) -> ToolError {
    ToolError::Execution(e.to_string())
}
