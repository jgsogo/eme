//! Update issue metadata only with EME repository write permission.
use crate::{GitHubRuntimeConfig, audit};
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Map, Value, json};

pub(crate) struct GitHubIssueUpdate {
    runtime: Option<GitHubRuntimeConfig>,
}
impl GitHubIssueUpdate {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubIssueUpdate {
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
        let mut body = Map::new();
        for field in ["title", "body"] {
            if let Some(value) = arguments.get(field) {
                if !value.is_string() {
                    return Err(ToolError::Execution(format!("'{field}' must be a string")));
                }
                body.insert(field.into(), value.clone());
            }
        }
        if let Some(state) = arguments.get("state") {
            let state = state
                .as_str()
                .ok_or_else(|| ToolError::Execution("'state' must be a string".into()))?;
            if !["open", "closed"].contains(&state) {
                return Err(ToolError::Execution("state must be open or closed".into()));
            }
            body.insert("state".into(), json!(state));
        }
        if body.is_empty() {
            return Err(ToolError::Execution(
                "at least one of title, body, or state must be supplied".into(),
            ));
        }
        let client = runtime
            .client_for_repository(user_id, repository, true)
            .await
            .map_err(execution)?;
        let issue: Value = client
            .patch(
                &format!("/repos/{repository}/issues/{number}"),
                Value::Object(body),
            )
            .await
            .map_err(execution)?;
        audit::record(context, user_id, repository, "issue.update", true);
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
    matches!((p.next(),p.next(),p.next()),(Some(a),Some(b),None) if !a.is_empty()&&!b.is_empty()&&a.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-')&&b.bytes().all(|c|c.is_ascii_alphanumeric()||b"-_.".contains(&c))&&b!="."&&b!="..")
}
fn execution(e: crate::GitHubError) -> ToolError {
    ToolError::Execution(e.to_string())
}
