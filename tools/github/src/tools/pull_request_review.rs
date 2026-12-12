//! Submit a pull-request review only with EME repository write permission.
use crate::{GitHubRuntimeConfig, audit};
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

pub(crate) struct GitHubPullRequestReview {
    runtime: Option<GitHubRuntimeConfig>,
}
impl GitHubPullRequestReview {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubPullRequestReview {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ToolError::Configuration("GitHub integration is not configured".into())
        })?;
        let user_id = context.user_id.as_deref().ok_or_else(|| {
            ToolError::Configuration("GitHub requires an authenticated EME user".into())
        })?;
        let repository = required(&arguments, "repository")?;
        let number = arguments
            .get("pull_request_number")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0)
            .ok_or_else(|| {
                ToolError::Execution("pull_request_number must be a positive integer".into())
            })?;
        let event = arguments
            .get("event")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::Execution("missing required 'event'".into()))?;
        if !["APPROVE", "COMMENT", "REQUEST_CHANGES"].contains(&event) {
            return Err(ToolError::Execution(
                "event must be APPROVE, COMMENT, or REQUEST_CHANGES".into(),
            ));
        }
        let body = arguments.get("body").and_then(Value::as_str).unwrap_or("");
        if event != "APPROVE" && body.trim().is_empty() {
            return Err(ToolError::Execution(
                "a review body is required for COMMENT and REQUEST_CHANGES".into(),
            ));
        }
        if !valid_repository(repository) {
            return Err(ToolError::Execution("repository must be owner/name".into()));
        }
        let client = runtime
            .client_for_repository(user_id, repository, true)
            .await
            .map_err(execution)?;
        let review: Value = client
            .post(
                &format!("/repos/{repository}/pulls/{number}/reviews"),
                json!({"event":event,"body":body}),
            )
            .await
            .map_err(execution)?;
        audit::record(context, user_id, repository, "pull_request.review", true);
        Ok(
            json!({"repository":repository,"pull_request_number":number,"review":review})
                .to_string(),
        )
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
    matches!((p.next(),p.next(),p.next()),(Some(a),Some(b),None) if !a.is_empty()&&!b.is_empty()&&a.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-')&&b.bytes().all(|c|c.is_ascii_alphanumeric()||b"-_.".contains(&c))&&b!="."&&b!="..")
}
fn execution(e: crate::GitHubError) -> ToolError {
    ToolError::Execution(e.to_string())
}
