//! User-scoped discovery of GitHub App installations and repositories.

use reqwest::{Client, redirect::Policy};
use serde::Deserialize;

use crate::GitHubError;

const API_ROOT: &str = "https://api.github.com";

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubInstallation {
    pub id: u64,
    pub account: GitHubAccount,
    #[serde(default)]
    pub repository_selection: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubAccount {
    pub login: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubRepository {
    pub id: u64,
    pub name: String,
    pub full_name: String,
    pub private: bool,
    #[serde(default)]
    pub default_branch: String,
}

#[derive(Deserialize)]
struct InstallationList {
    installations: Vec<GitHubInstallation>,
}

#[derive(Deserialize)]
struct RepositoryList {
    repositories: Vec<GitHubRepository>,
}

/// A GitHub user token is used only for discovering installations granted to that user.
#[derive(Clone)]
pub struct GitHubUserClient {
    http: Client,
    token: String,
}

impl GitHubUserClient {
    pub fn new(token: impl Into<String>) -> Result<Self, GitHubError> {
        let token = token.into();
        if token.trim().is_empty() {
            return Err(GitHubError::Configuration(
                "GitHub user token is empty".into(),
            ));
        }
        let http = Client::builder()
            .user_agent("EME-AI-Platform")
            .redirect(Policy::none())
            .https_only(true)
            .build()?;
        Ok(Self { http, token })
    }

    pub async fn installations(&self) -> Result<Vec<GitHubInstallation>, GitHubError> {
        let mut output = Vec::new();
        for page in 1..=100 {
            let response = self
                .http
                .get(format!(
                    "{API_ROOT}/user/installations?per_page=100&page={page}"
                ))
                .bearer_auth(&self.token)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .send()
                .await?;
            let values = decode::<InstallationList>(response).await?.installations;
            let count = values.len();
            output.extend(values);
            if count < 100 {
                return Ok(output);
            }
        }
        Err(GitHubError::Configuration(
            "GitHub installation pagination exceeded 100 pages".into(),
        ))
    }

    pub async fn installation_repositories(
        &self,
        installation_id: u64,
    ) -> Result<Vec<GitHubRepository>, GitHubError> {
        if installation_id == 0 {
            return Err(GitHubError::Configuration(
                "installation ID must be positive".into(),
            ));
        }
        let mut output = Vec::new();
        for page in 1..=100 {
            let response = self.http
                .get(format!("{API_ROOT}/user/installations/{installation_id}/repositories?per_page=100&page={page}"))
                .bearer_auth(&self.token)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .send().await?;
            let values = decode::<RepositoryList>(response).await?.repositories;
            let count = values.len();
            output.extend(values);
            if count < 100 {
                return Ok(output);
            }
        }
        Err(GitHubError::Configuration(
            "GitHub repository pagination exceeded 100 pages".into(),
        ))
    }
}

async fn decode<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, GitHubError> {
    let status = response.status();
    let bytes = response.bytes().await?;
    if !status.is_success() {
        return Err(GitHubError::Api {
            status: status.as_u16(),
            message: String::from_utf8_lossy(&bytes).chars().take(512).collect(),
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
}
