//! Agent-facing GitHub repository, issue, and pull-request tools.

mod issue_create;
mod issue_update;
mod issue_get;
mod issue_comment;
mod issue_list;
mod pull_request_list;
mod pull_request_get;
mod pull_request_diff;
mod pull_request_files;
mod pull_request_reviews;
mod pull_request_create;
mod pull_request_review;
mod repository_get;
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
        issue_create::GitHubIssueCreate::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("repository_get.toml"),
        repository_get::GitHubRepositoryGet::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("issue_get.toml"),
        issue_get::GitHubIssueGet::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("pull_request_get.toml"),
        pull_request_get::GitHubPullRequestGet::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("pull_request_diff.toml"),
        pull_request_diff::GitHubPullRequestDiff::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("pull_request_files.toml"),
        pull_request_files::GitHubPullRequestFiles::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("pull_request_reviews.toml"),
        pull_request_reviews::GitHubPullRequestReviews::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("issue_comment.toml"),
        issue_comment::GitHubIssueComment::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("issue_update.toml"),
        issue_update::GitHubIssueUpdate::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("pull_request_create.toml"),
        pull_request_create::GitHubPullRequestCreate::new(runtime.clone()),
    )?;
    registry.register_from_file(
        data_dir.join("pull_request_review.toml"),
        pull_request_review::GitHubPullRequestReview::new(runtime),
    )?;
    Ok(())
}
