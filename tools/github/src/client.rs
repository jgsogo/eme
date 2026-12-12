//! Authenticated GitHub REST API client.

use reqwest::{Client, Method, Response, redirect::Policy};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{GitHubAppConfig, GitHubError, InstallationAccessToken};

const API_ROOT: &str = "https://api.github.com";

/// A client authenticated as one GitHub App installation.
#[derive(Clone)]
pub struct GitHubClient {
    http: Client,
    installation_token: String,
}

impl GitHubClient {
    /// Exchange an App JWT for an installation-scoped access token.
    pub async fn for_installation(
        app: &GitHubAppConfig,
        installation_id: u64,
    ) -> Result<(Self, InstallationAccessToken), GitHubError> {
        if installation_id == 0 {
            return Err(GitHubError::Configuration(
                "installation ID must be positive".into(),
            ));
        }
        let http = Client::builder()
            .user_agent("EME-AI-Platform")
            .redirect(Policy::none())
            .https_only(true)
            .build()?;
        let jwt = app.app_jwt()?;
        let response = http
            .post(format!(
                "{API_ROOT}/app/installations/{installation_id}/access_tokens"
            ))
            .bearer_auth(jwt)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await?;
        let token = decode_response::<InstallationAccessToken>(response).await?;
        let client = Self {
            http,
            installation_token: token.token.clone(),
        };
        Ok((client, token))
    }

    /// Perform a JSON request against a fixed GitHub API origin.
    pub async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, GitHubError> {
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.contains('#')
            || path.contains('\\')
            || path
                .split('?')
                .next()
                .unwrap_or(path)
                .split('/')
                .any(|part| part == "." || part == "..")
        {
            return Err(GitHubError::Configuration(
                "GitHub API path must be a safe absolute API path".into(),
            ));
        }
        let mut request = self
            .http
            .request(method, format!("{API_ROOT}{path}"))
            .bearer_auth(&self.installation_token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(body) = body {
            request = request.json(&body);
        }
        decode_response(request.send().await?).await
    }

    /// Fetch a text representation such as a pull-request diff.
    pub async fn get_text(&self, path: &str, accept: &str) -> Result<String, GitHubError> {
        if !path.starts_with('/')
            || path.starts_with("//")
            || path.contains("..")
            || path.contains('#')
            || path.contains('\\')
        {
            return Err(GitHubError::Configuration(
                "GitHub API path must be a safe absolute API path".into(),
            ));
        }
        let response = self
            .http
            .get(format!("{API_ROOT}{path}"))
            .bearer_auth(&self.installation_token)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await?;
        let status = response.status();
        let bytes = response.bytes().await?;
        if !status.is_success() {
            return Err(GitHubError::Api {
                status: status.as_u16(),
                message: String::from_utf8_lossy(&bytes).chars().take(512).collect(),
            });
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, GitHubError> {
        self.request(Method::GET, path, None).await
    }

    pub async fn patch<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Value,
    ) -> Result<T, GitHubError> {
        self.request(Method::PATCH, path, Some(body)).await
    }

    pub async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Value,
    ) -> Result<T, GitHubError> {
        self.request(Method::POST, path, Some(body)).await
    }
}

async fn decode_response<T: DeserializeOwned>(response: Response) -> Result<T, GitHubError> {
    let status = response.status();
    let bytes = response.bytes().await?;
    if !status.is_success() {
        let message = String::from_utf8_lossy(&bytes);
        return Err(GitHubError::Api {
            status: status.as_u16(),
            message: message.chars().take(512).collect(),
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
}
