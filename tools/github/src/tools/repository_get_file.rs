//! Read a text file from an authorized GitHub repository.

use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::{GitHubRuntimeConfig, audit};

pub(crate) struct GitHubRepositoryGetFile {
    runtime: Option<GitHubRuntimeConfig>,
}

impl GitHubRepositoryGetFile {
    pub(crate) fn new(runtime: Option<GitHubRuntimeConfig>) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Tool for GitHubRepositoryGetFile {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ToolError::Configuration("GitHub integration is not configured".into())
        })?;
        let user_id = context.user_id.as_deref().ok_or_else(|| {
            ToolError::Configuration("GitHub requires an authenticated EME user".into())
        })?;
        let repository = required(&arguments, "repository")?;
        let path = required(&arguments, "path")?;
        if !valid_repository(repository)
            || path.starts_with('/')
            || path.split('/').any(|part| part == "..")
        {
            return Err(ToolError::Execution(
                "repository must be owner/name and path must stay inside the repository".into(),
            ));
        }
        let client = runtime
            .client_for_repository(user_id, repository, false)
            .await
            .map_err(execution)?;
        let encoded_path = path
            .split('/')
            .map(urlencoding)
            .collect::<Vec<_>>()
            .join("/");
        let response: Value = client
            .get(&format!("/repos/{repository}/contents/{encoded_path}"))
            .await
            .map_err(execution)?;
        let encoding = response
            .get("encoding")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let content = response
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ToolError::Execution(
                    "GitHub did not return file content (the path may refer to a directory or a large file)".into(),
                )
            })?;
        if encoding != "base64" {
            return Err(ToolError::Execution(format!(
                "unsupported GitHub file encoding: {encoding}"
            )));
        }
        let compact = content
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>();
        let bytes = STANDARD
            .decode(compact)
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        let text = String::from_utf8(bytes)
            .map_err(|_| ToolError::Execution("file is not UTF-8 text".into()))?;
        audit::record(context, user_id, repository, "repository.get_file", false);
        Ok(json!({"repository":repository,"path":path,"content":text}).to_string())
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

fn urlencoding(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn execution(error: crate::GitHubError) -> ToolError {
    ToolError::Execution(error.to_string())
}
