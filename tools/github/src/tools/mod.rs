//! Agent-facing GitHub repository, issue, and pull-request tools.

mod issue_create;
mod issue_list;
mod pull_request_list;
mod repository_get_file;

use agent_config::ConfigError;
use agent_runtime::ToolRegistry;

use crate::GitHubRuntimeConfig;

pub fn register_tools(
    registry: &mut ToolRegistry,
    runtime: Option<GitHubRuntimeConfig>,
) -> Result<(), ConfigError> {
    let data_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data");
    registry.register_from_file(
        data_dir.join("repository_get_file.toml"),
        repository_get_file::GitHubRepositoryGetFile::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("issue_list.toml"),
        issue_list::GitHubIssueList::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("pull_request_list.toml"),
        pull_request_list::GitHubPullRequestList::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("issue_create.toml"),
        issue_create::GitHubIssueCreate::new(runtime),
    )?;
    Ok(())
}
