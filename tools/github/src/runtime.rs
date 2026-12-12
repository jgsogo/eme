//! Trusted runtime services for repository-scoped GitHub access.

use std::sync::Arc;

use async_trait::async_trait;

use crate::{GitHubClient, GitHubError};

/// Resolves an installation client only after enforcing the user's EME policy.
///
/// Implementations must verify that the authenticated EME user owns the
/// connection, the repository was selected for that connection, and the
/// requested operation is enabled for that repository.
#[async_trait]
pub trait GitHubAccessProvider: Send + Sync {
    async fn client_for_repository(
        &self,
        user_id: &str,
        repository: &str,
        write: bool,
    ) -> Result<GitHubClient, GitHubError>;
}

/// Server-composed GitHub access policy. This value contains trusted services
/// and must never be serialized or exposed to the model.
#[derive(Clone)]
pub struct GitHubRuntimeConfig {
    access: Arc<dyn GitHubAccessProvider>,
}

impl GitHubRuntimeConfig {
    pub fn new(access: Arc<dyn GitHubAccessProvider>) -> Self {
        Self { access }
    }

    pub(crate) async fn client_for_repository(
        &self,
        user_id: &str,
        repository: &str,
        write: bool,
    ) -> Result<GitHubClient, GitHubError> {
        self.access
            .client_for_repository(user_id, repository, write)
            .await
    }
}
