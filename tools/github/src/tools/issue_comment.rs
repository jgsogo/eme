//! Create an issue comment only with explicit EME write permission.
use crate::GitHubRuntimeConfig;
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

pub(crate) struct GitHubIssueComment {
    runtime: Option<GitHubRuntimeConfig>,
}
impl GitHubIssueComment {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubIssueComment {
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
        let body = required(&arguments, "body")?;
        if !valid_repository(repository) {
            return Err(ToolError::Execution("repository must be owner/name".into()));
        }
        if body.len() > 60000 {
            return Err(ToolError::Execution(
                "comment body exceeds 60000 bytes".into(),
            ));
        }
        let client = runtime
            .client_for_repository(user_id, repository, true)
            .await
            .map_err(execution)?;
        let comment: Value = client
            .post(
                &format!("/repos/{repository}/issues/{number}/comments"),
                json!({"body":body}),
            )
            .await
            .map_err(execution)?;
        Ok(json!({"repository":repository,"issue_number":number,"comment":comment}).to_string())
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
