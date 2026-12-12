//! Read repository metadata after EME policy authorization.
use crate::{GitHubRuntimeConfig, audit};
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

pub(crate) struct GitHubRepositoryGet {
    runtime: Option<GitHubRuntimeConfig>,
}
impl GitHubRepositoryGet {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubRepositoryGet {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ToolError::Configuration("GitHub integration is not configured".into())
        })?;
        let user_id = context.user_id.as_deref().ok_or_else(|| {
            ToolError::Configuration("GitHub requires an authenticated EME user".into())
        })?;
        let repository = required(&arguments, "repository")?;
        if !valid_repository(repository) {
            return Err(ToolError::Execution("repository must be owner/name".into()));
        }
        let client = runtime
            .client_for_repository(user_id, repository, false)
            .await
            .map_err(execution)?;
        let value: Value = client
            .get(&format!("/repos/{repository}"))
            .await
            .map_err(execution)?;
        audit::record(context, user_id, repository, "repository.get", false);
        Ok(json!({"id":value["id"],"name":value["name"],"full_name":value["full_name"],"description":value["description"],"private":value["private"],"default_branch":value["default_branch"],"html_url":value["html_url"],"archived":value["archived"],"visibility":value["visibility"]}).to_string())
    }
}
fn required<'a>(value: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| ToolError::Execution(format!("missing required '{key}'")))
}
fn valid_repository(value: &str) -> bool {
    let mut p = value.split('/');
    matches!((p.next(),p.next(),p.next()),(Some(a),Some(b),None) if !a.is_empty() && !b.is_empty() && a.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-') && b.bytes().all(|c|c.is_ascii_alphanumeric()||b"-_.".contains(&c)))
}
fn execution(error: crate::GitHubError) -> ToolError {
    ToolError::Execution(error.to_string())
}
