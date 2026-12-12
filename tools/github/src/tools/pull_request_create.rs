//! Create a pull request only with EME repository write permission.
use crate::{GitHubRuntimeConfig, audit};
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

pub(crate) struct GitHubPullRequestCreate {
    runtime: Option<GitHubRuntimeConfig>,
}
impl GitHubPullRequestCreate {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubPullRequestCreate {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ToolError::Configuration("GitHub integration is not configured".into())
        })?;
        let user_id = context.user_id.as_deref().ok_or_else(|| {
            ToolError::Configuration("GitHub requires an authenticated EME user".into())
        })?;
        let repository = required(&arguments, "repository")?;
        let title = required(&arguments, "title")?;
        let head = required(&arguments, "head")?;
        let base = required(&arguments, "base")?;
        if !valid_repository(repository) {
            return Err(ToolError::Execution("repository must be owner/name".into()));
        }
        if !valid_branch(head) || !valid_branch(base) {
            return Err(ToolError::Execution(
                "head and base must be valid Git branch names".into(),
            ));
        }
        if title.len() > 256 {
            return Err(ToolError::Execution(
                "pull request title exceeds 256 bytes".into(),
            ));
        }
        let body = arguments.get("body").and_then(Value::as_str).unwrap_or("");
        let draft = arguments
            .get("draft")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let client = runtime
            .client_for_repository(user_id, repository, true)
            .await
            .map_err(execution)?;
        let pr: Value = client
            .post(
                &format!("/repos/{repository}/pulls"),
                json!({"title":title,"head":head,"base":base,"body":body,"draft":draft}),
            )
            .await
            .map_err(execution)?;
        audit::record(context, user_id, repository, "pull_request.create", true);
        Ok(json!({"repository":repository,"pull_request":pr}).to_string())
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
fn valid_branch(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 255
        && !v.starts_with('/')
        && !v.ends_with('/')
        && !v.contains("..")
        && !v.contains("//")
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
}
fn execution(e: crate::GitHubError) -> ToolError {
    ToolError::Execution(e.to_string())
}
