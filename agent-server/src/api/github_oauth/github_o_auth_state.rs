//! Server-owned GitHub integration configuration and trusted runtime state.

use super::*;

#[derive(Clone)]
pub struct GitHubOAuthState {
    pub(super) app: Option<GitHubAppConfig>,
    pub(super) oauth: Option<GitHubOAuthConfig>,
    pub(super) connections: Option<SqliteExternalConnectionStore>,
    pub(super) repositories: Option<SqliteGitHubRepositoryStore>,
    pub(super) app_slug: Option<String>,
    pub(super) clients: Arc<GitHubClientCache>,
}
