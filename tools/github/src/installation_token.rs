//! Installation access token returned by GitHub.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct InstallationAccessToken {
    pub token: String,
    pub expires_at: String,
    #[serde(default)]
    pub permissions: serde_json::Value,
    #[serde(default)]
    pub repository_selection: Option<String>,
}
