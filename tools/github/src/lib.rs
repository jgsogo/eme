//! GitHub App integration primitives for EME.
//!
//! This crate owns GitHub-specific authentication and API transport. It creates
//! short-lived GitHub App JWTs, exchanges them for installation access tokens,
//! and provides user- and installation-scoped GitHub REST API clients.
//!
//! EME user identity, installation selection, repository policy, and agent
//! authorization remain server concerns. This crate never decides which
//! repositories or operations an agent is allowed to access.

mod app;
mod client;
mod error;
mod installation_token;
mod oauth;
mod user_client;

pub use app::GitHubAppConfig;
pub use client::GitHubClient;
pub use error::GitHubError;
pub use installation_token::InstallationAccessToken;
pub use oauth::{GitHubOAuthConfig, GitHubUserToken, authorization_url, exchange_code};
pub use user_client::{GitHubInstallation, GitHubRepository, GitHubUserClient};
