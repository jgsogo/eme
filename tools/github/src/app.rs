//! GitHub App configuration and short-lived App JWT signing.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    rand::SystemRandom,
    signature::{RSA_PKCS1_SHA256, RsaKeyPair},
};
use serde::Serialize;

use crate::GitHubError;

/// Server-only GitHub App credentials. Never serialize or expose this value.
#[derive(Clone)]
pub struct GitHubAppConfig {
    app_id: String,
    private_key_pem: String,
}

#[derive(Serialize)]
struct Claims<'a> {
    iat: u64,
    exp: u64,
    iss: &'a str,
}

impl GitHubAppConfig {
    pub fn new(
        app_id: impl Into<String>,
        private_key_pem: impl Into<String>,
    ) -> Result<Self, GitHubError> {
        let app_id = app_id.into();
        let private_key_pem = private_key_pem.into();
        if app_id.trim().is_empty() || private_key_pem.trim().is_empty() {
            return Err(GitHubError::Configuration(
                "app ID and private key are required".into(),
            ));
        }
        Ok(Self {
            app_id,
            private_key_pem,
        })
    }

    /// Create a GitHub App JWT valid for at most nine minutes.
    pub fn app_jwt(&self) -> Result<String, GitHubError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| GitHubError::Signing(error.to_string()))?
            .as_secs();
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let claims = serde_json::to_vec(&Claims {
            iat: now.saturating_sub(30),
            exp: now + 9 * 60,
            iss: &self.app_id,
        })?;
        let payload = URL_SAFE_NO_PAD.encode(claims);
        let message = format!("{header}.{payload}");

        let der = decode_private_key(&self.private_key_pem)?;
        let key = RsaKeyPair::from_der(&der).map_err(|error| {
            GitHubError::Configuration(format!("invalid RSA private key: {error}"))
        })?;
        let mut signature = vec![0; key.public().modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            message.as_bytes(),
            &mut signature,
        )
        .map_err(|error| GitHubError::Signing(error.to_string()))?;
        Ok(format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }
}

fn decode_private_key(pem: &str) -> Result<Vec<u8>, GitHubError> {
    let body = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .map(str::trim)
        .collect::<String>();
    if body.is_empty() {
        return Err(GitHubError::Configuration(
            "private key PEM is empty".into(),
        ));
    }
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|error| GitHubError::Configuration(format!("invalid private key PEM: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_app_credentials() {
        assert!(GitHubAppConfig::new("", "key").is_err());
        assert!(GitHubAppConfig::new("123", "").is_err());
    }

    #[test]
    fn rejects_non_pem_key_when_signing() {
        let config = GitHubAppConfig::new("123", "not a PEM key").unwrap();
        assert!(config.app_jwt().is_err());
    }
}
