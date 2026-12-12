//! GitHub App user authorization flow.

use reqwest::{Client, redirect::Policy};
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
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub refresh_token_expires_in: Option<u64>,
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
        .redirect(Policy::none())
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

/// Authenticated GitHub account identity returned by GET /user.
#[derive(Debug, Clone, Deserialize)]
pub struct GitHubAuthenticatedUser {
    pub id: u64,
    pub login: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

/// Refresh an expiring GitHub App user access token.
pub async fn refresh_user_token(
    config: &GitHubOAuthConfig,
    refresh_token: &str,
) -> Result<GitHubUserToken, GitHubError> {
    if refresh_token.trim().is_empty() {
        return Err(GitHubError::Configuration(
            "GitHub refresh token is empty".into(),
        ));
    }
    let client = Client::builder()
        .user_agent("EME-AI-Platform")
        .redirect(Policy::none())
        .https_only(true)
        .build()?;
    let response = client
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .json(&serde_json::json!({
            "client_id": config.client_id,
            "client_secret": config.client_secret,
            "grant_type": "refresh_token",
            "refresh_token": refresh_token
        }))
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

/// Resolve the stable GitHub account ID associated with an OAuth user token.
pub async fn fetch_authenticated_user(
    access_token: &str,
) -> Result<GitHubAuthenticatedUser, GitHubError> {
    if access_token.trim().is_empty() {
        return Err(GitHubError::Configuration(
            "GitHub user token is empty".into(),
        ));
    }
    let client = Client::builder()
        .user_agent("EME-AI-Platform")
        .redirect(Policy::none())
        .https_only(true)
        .build()?;
    let response = client
        .get("https://api.github.com/user")
        .bearer_auth(access_token)
        .header("Accept", "application/vnd.github+json")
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
    let user: GitHubAuthenticatedUser = serde_json::from_slice(&bytes)?;
    if user.id == 0 || user.login.trim().is_empty() {
        return Err(GitHubError::Configuration(
            "GitHub returned an incomplete authenticated identity".into(),
        ));
    }
    Ok(user)
}

/// Revoke a GitHub App user authorization when an EME connection is removed.
pub async fn revoke_user_token(
    config: &GitHubOAuthConfig,
    access_token: &str,
) -> Result<(), GitHubError> {
    if access_token.trim().is_empty() {
        return Ok(());
    }
    let client = Client::builder()
        .user_agent("EME-AI-Platform")
        .redirect(Policy::none())
        .https_only(true)
        .build()?;
    let response = client
        .delete(format!(
            "https://api.github.com/applications/{}/grant",
            config.client_id
        ))
        .basic_auth(&config.client_id, Some(&config.client_secret))
        .json(&serde_json::json!({"access_token": access_token}))
        .send()
        .await?;
    if response.status().is_success() || response.status().as_u16() == 404 {
        return Ok(());
    }
    let status = response.status();
    let body = response.bytes().await?;
    Err(GitHubError::Api {
        status: status.as_u16(),
        message: String::from_utf8_lossy(&body).chars().take(512).collect(),
    })
}

#[cfg(test)]
mod github_oauth_tests {
    use super::*;

    #[test]
    fn authorization_url_contains_fixed_github_origin_and_csrf_state() {
        let config = GitHubOAuthConfig {
            client_id: "client-id".into(),
            client_secret: "client-secret".into(),
            redirect_uri: "http://localhost:3000/integrations/github/oauth/callback".into(),
        };
        let url = authorization_url(&config, "one-time-state").unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some("github.com"));
        assert_eq!(
            url.query_pairs()
                .find(|(key, _)| key == "state")
                .map(|(_, value)| value.into_owned()),
            Some("one-time-state".into())
        );
        assert_eq!(
            url.query_pairs()
                .find(|(key, _)| key == "redirect_uri")
                .map(|(_, value)| value.into_owned()),
            Some(config.redirect_uri)
        );
    }

    #[test]
    fn authorization_url_rejects_missing_state_or_client_configuration() {
        let config = GitHubOAuthConfig {
            client_id: "".into(),
            client_secret: "secret".into(),
            redirect_uri: "http://localhost:3000/callback".into(),
        };
        assert!(authorization_url(&config, "state").is_err());
        let config = GitHubOAuthConfig {
            client_id: "client".into(),
            client_secret: "secret".into(),
            redirect_uri: "http://localhost:3000/callback".into(),
        };
        assert!(authorization_url(&config, "").is_err());
    }
}
