//! GitHub App integration and agent tools for EME.
//!
//! This crate owns GitHub-specific authentication, API transport, and the
//! agent-facing repository, issue, and pull-request tools. It supports both
//! user-scoped installation discovery and installation-scoped API access.
//!
//! EME user identity, installation selection, repository policy, and agent
//! authorization remain server concerns. A trusted access provider must approve
//! every repository operation; the tools never infer permissions from model input.

mod app;
mod audit;
mod client;
mod error;
mod installation_token;
mod oauth;
mod runtime;
mod tools;
mod user_client;

pub use app::GitHubAppConfig;
pub use client::GitHubClient;
pub use error::GitHubError;
pub use installation_token::InstallationAccessToken;
pub use oauth::{
    GitHubAuthenticatedUser, GitHubOAuthConfig, GitHubUserToken, authorization_url, exchange_code,
    fetch_authenticated_user, refresh_user_token, revoke_user_token,
};
pub use runtime::{GitHubAccessProvider, GitHubRuntimeConfig};
pub use tools::register_tools;
pub use user_client::{GitHubInstallation, GitHubRepository, GitHubUserClient};
