//! GitHub App user authorization flow.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::GitHubError;

#[derive(Clone)]
pub struct GitHubOAuthConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uri: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubUserToken {
    pub access_token: String,
    pub token_type: String,
    #[serde(default)]
    pub scope: String,
}

#[derive(Serialize)]
struct TokenRequest<'a> {
    client_id: &'a str,
    client_secret: &'a str,
    code: &'a str,
    redirect_uri: &'a str,
}

pub fn authorization_url(config: &GitHubOAuthConfig, state: &str) -> Result<Url, GitHubError> {
    if config.client_id.trim().is_empty()
        || config.redirect_uri.trim().is_empty()
        || state.trim().is_empty()
    {
        return Err(GitHubError::Configuration(
            "GitHub OAuth client ID, redirect URI and state are required".into(),
        ));
    }
    let mut url = Url::parse("https://github.com/login/oauth/authorize")
        .map_err(|error| GitHubError::Configuration(error.to_string()))?;
    url.query_pairs_mut()
        .append_pair("client_id", &config.client_id)
        .append_pair("redirect_uri", &config.redirect_uri)
        .append_pair("state", state)
        .append_pair("allow_signup", "false");
    Ok(url)
}

pub async fn exchange_code(
    config: &GitHubOAuthConfig,
    code: &str,
) -> Result<GitHubUserToken, GitHubError> {
    if code.trim().is_empty() || config.client_secret.is_empty() {
        return Err(GitHubError::Configuration(
            "authorization code and OAuth client secret are required".into(),
        ));
    }
    let response = Client::builder()
        .user_agent("EME-AI-Platform")
        .https_only(true)
        .build()?
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .json(&TokenRequest {
            client_id: &config.client_id,
            client_secret: &config.client_secret,
            code,
            redirect_uri: &config.redirect_uri,
        })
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
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    if let Some(message) = value.get("error_description").and_then(|v| v.as_str()) {
        return Err(GitHubError::Api {
            status: 400,
            message: message.to_owned(),
        });
    }
    Ok(serde_json::from_value(value)?)
}
