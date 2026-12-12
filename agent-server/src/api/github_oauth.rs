//! Authenticated GitHub App connection, installation discovery and repository policy API.

mod github_o_auth_state;

use std::{collections::HashMap, path::Path, str::FromStr, sync::Arc};

use actix_web::{
    HttpRequest, HttpResponse, Responder, Scope, delete, get, post, put,
    web::{self, Data, Json, Path as PathParam, Query},
};
use agent_storage::{
    ExternalConnection, ExternalConnectionId, ExternalConnectionStatus, ExternalConnectionStore,
    FileUserIdentityStore, GitHubRepositoryAccess, NewExternalAuthorization, NewExternalConnection,
    SqliteExternalConnectionStore, SqliteGitHubRepositoryStore, UserId, UserIdentityStore,
};
use chrono::{Duration as ChronoDuration, Utc};
use github_tool::{
    GitHubAccessProvider, GitHubAppConfig, GitHubClient, GitHubOAuthConfig, GitHubRuntimeConfig,
    GitHubUserClient, authorization_url, exchange_code, fetch_authenticated_user,
    refresh_user_token, revoke_user_token,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

pub use github_o_auth_state::GitHubOAuthState;

const AUTHORIZATION_TTL_MINUTES: i64 = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredGitHubUserCredential {
    access_token: String,
    refresh_token: Option<String>,
    access_token_expires_at: Option<i64>,
    refresh_token_expires_at: Option<i64>,
}

impl GitHubOAuthState {
    pub fn from_env(data_dir: &Path) -> Result<Self, String> {
        let app_id = std::env::var("GITHUB_APP_ID").ok();
        let private_key = std::env::var("GITHUB_APP_PRIVATE_KEY").ok();
        let client_id = std::env::var("GITHUB_APP_CLIENT_ID").ok();
        let client_secret = std::env::var("GITHUB_APP_CLIENT_SECRET").ok();
        let redirect_uri = std::env::var("GITHUB_APP_REDIRECT_URI").ok();
        let app_slug = std::env::var("GITHUB_APP_SLUG").ok();
        let encryption_key = std::env::var("EME_CREDENTIAL_ENCRYPTION_KEY").ok();
        let github_credentials = [
            app_id.is_some(),
            private_key.is_some(),
            client_id.is_some(),
            client_secret.is_some(),
            redirect_uri.is_some(),
        ];
        if github_credentials.iter().all(|value| !*value) {
            return Ok(Self::disabled(app_slug));
        }
        if github_credentials.iter().any(|value| !*value) || encryption_key.is_none() {
            return Err("GitHub integration requires GITHUB_APP_ID, GITHUB_APP_PRIVATE_KEY, GITHUB_APP_CLIENT_ID, GITHUB_APP_CLIENT_SECRET, GITHUB_APP_REDIRECT_URI, and EME_CREDENTIAL_ENCRYPTION_KEY".to_owned());
        }
        let private_key = private_key.unwrap_or_default().replace("\\n", "\n");
        let app = GitHubAppConfig::new(app_id.unwrap_or_default(), private_key)
            .map_err(|error| error.to_string())?;
        let oauth = GitHubOAuthConfig {
            client_id: client_id.unwrap_or_default(),
            client_secret: client_secret.unwrap_or_default(),
            redirect_uri: redirect_uri.unwrap_or_default(),
        };
        let key = parse_encryption_key(encryption_key.as_deref().unwrap_or_default())?;
        let database_path = data_dir.join("external_connections.sqlite");
        let connections = SqliteExternalConnectionStore::open(&database_path, key)
            .map_err(|error| format!("opening external connection storage: {error}"))?;
        let repositories = SqliteGitHubRepositoryStore::open(&database_path)
            .map_err(|error| format!("opening GitHub repository policy storage: {error}"))?;
        Ok(Self {
            app: Some(app),
            oauth: Some(oauth),
            connections: Some(connections),
            repositories: Some(repositories),
            app_slug,
            clients: Arc::new(GitHubClientCache::default()),
        })
    }

    fn disabled(app_slug: Option<String>) -> Self {
        Self {
            app: None,
            oauth: None,
            connections: None,
            repositories: None,
            app_slug,
            clients: Arc::new(GitHubClientCache::default()),
        }
    }

    fn enabled(&self) -> bool {
        self.app.is_some()
            && self.oauth.is_some()
            && self.connections.is_some()
            && self.repositories.is_some()
    }

    pub fn runtime(&self) -> Option<GitHubRuntimeConfig> {
        let app = self.app.clone()?;
        let connections = Arc::new(self.connections.clone()?);
        let repositories = Arc::new(self.repositories.clone()?);
        Some(GitHubRuntimeConfig::new(Arc::new(
            GitHubServerAccessProvider {
                app,
                connections,
                repositories,
                clients: self.clients.clone(),
            },
        )))
    }

    fn installation_url(&self) -> Option<String> {
        self.app_slug
            .as_ref()
            .map(|slug| format!("https://github.com/apps/{slug}/installations/new"))
    }
}

fn parse_encryption_key(value: &str) -> Result<[u8; 32], String> {
    if value.len() != 64 || !value.is_ascii() {
        return Err(
            "EME_CREDENTIAL_ENCRYPTION_KEY must contain exactly 64 hexadecimal characters"
                .to_owned(),
        );
    }
    let mut key = [0_u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        let start = index * 2;
        *byte = u8::from_str_radix(&value[start..start + 2], 16)
            .map_err(|_| "EME_CREDENTIAL_ENCRYPTION_KEY must be hexadecimal".to_owned())?;
    }
    Ok(key)
}

fn current_user_id(
    request: &HttpRequest,
    auth: &crate::auth::TelegramAuth,
    identities: &FileUserIdentityStore,
) -> Result<UserId, HttpResponse> {
    let owner = auth
        .owner_for_request(request)
        .ok_or_else(|| HttpResponse::Unauthorized().finish())?;
    let subject = owner
        .strip_prefix("telegram:")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| HttpResponse::Unauthorized().finish())?;
    let identity = identities
        .find_identity("telegram", subject)
        .map_err(|_| HttpResponse::InternalServerError().finish())?
        .ok_or_else(|| HttpResponse::Unauthorized().finish())?;
    Ok(identity.user_id)
}

fn active_github_connection<'a>(
    store: &'a SqliteExternalConnectionStore,
    owner: UserId,
    id: &'a str,
) -> impl std::future::Future<Output = Result<ExternalConnection, HttpResponse>> + 'a {
    async move {
        let id = ExternalConnectionId::from_str(id)
            .map_err(|_| HttpResponse::BadRequest().body("Invalid GitHub connection ID"))?;
        let connection = store
            .get_connection(owner, id)
            .await
            .map_err(|error| {
                tracing::error!(%error, "could not load GitHub connection");
                HttpResponse::InternalServerError().finish()
            })?
            .filter(|connection| {
                connection.provider == "github"
                    && connection.status == ExternalConnectionStatus::Active
            })
            .ok_or_else(|| HttpResponse::NotFound().finish())?;
        Ok(connection)
    }
}

/// Decrypt and refresh the GitHub user token used only for installation discovery.
async fn user_access_token(
    state: &GitHubOAuthState,
    owner: UserId,
    connection: &ExternalConnection,
) -> Result<String, HttpResponse> {
    let store = state
        .connections
        .as_ref()
        .expect("enabled state has connection store");
    let stored = store
        .refresh_token(owner, connection.id)
        .await
        .map_err(|error| {
            tracing::error!(%error, "could not decrypt GitHub user credential");
            HttpResponse::InternalServerError().finish()
        })?;
    let mut credential = serde_json::from_str::<StoredGitHubUserCredential>(&stored).unwrap_or(
        StoredGitHubUserCredential {
            access_token: stored,
            refresh_token: None,
            access_token_expires_at: None,
            refresh_token_expires_at: None,
        },
    );
    if credential
        .access_token_expires_at
        .is_some_and(|expiry| expiry <= Utc::now().timestamp() + 60)
    {
        let Some(refresh_token) = credential.refresh_token.as_deref() else {
            let _ = store.mark_connection_broken(owner, connection.id).await;
            return Err(HttpResponse::BadGateway()
                .body("GitHub user authorization expired; reconnect the account"));
        };
        if credential
            .refresh_token_expires_at
            .is_some_and(|expiry| expiry <= Utc::now().timestamp())
        {
            let _ = store.mark_connection_broken(owner, connection.id).await;
            return Err(HttpResponse::BadGateway()
                .body("GitHub refresh token expired; reconnect the account"));
        }
        let refreshed = match refresh_user_token(
            state
                .oauth
                .as_ref()
                .expect("enabled state has OAuth config"),
            refresh_token,
        )
        .await
        {
            Ok(token) => token,
            Err(error) => {
                tracing::warn!(%error, "GitHub user token refresh failed");
                let _ = store.mark_connection_broken(owner, connection.id).await;
                return Err(HttpResponse::BadGateway()
                    .body("GitHub authorization expired; reconnect the account"));
            }
        };
        credential.access_token = refreshed.access_token;
        if refreshed.refresh_token.is_some() {
            credential.refresh_token = refreshed.refresh_token;
        }
        credential.access_token_expires_at = refreshed
            .expires_in
            .map(|seconds| Utc::now().timestamp() + seconds as i64);
        if let Some(seconds) = refreshed.refresh_token_expires_in {
            credential.refresh_token_expires_at = Some(Utc::now().timestamp() + seconds as i64);
        }
        let scopes = if refreshed.scope.trim().is_empty() {
            connection.granted_scopes.clone()
        } else {
            refreshed
                .scope
                .split_whitespace()
                .filter(|scope| !scope.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let encoded = serde_json::to_string(&credential).map_err(|error| {
            tracing::error!(%error, "could not serialize refreshed GitHub credential");
            HttpResponse::InternalServerError().finish()
        })?;
        store
            .update_credentials(owner, connection.id, Some(encoded), scopes)
            .await
            .map_err(|error| {
                tracing::error!(%error, "could not persist refreshed GitHub credential");
                HttpResponse::InternalServerError().finish()
            })?;
    }
    Ok(credential.access_token)
}

#[derive(Serialize)]
struct GitHubConnectionResponse {
    id: String,
    login: String,
    status: String,
    installation_url: Option<String>,
}

#[derive(Serialize)]
struct GitHubInstallationResponse {
    id: u64,
    account: String,
    repository_selection: String,
}

#[derive(Serialize)]
struct GitHubRepositoryResponse {
    id: u64,
    name: String,
    full_name: String,
    private: bool,
    default_branch: String,
    selected: bool,
    read_enabled: bool,
    write_enabled: bool,
}

#[derive(Deserialize)]
struct GitHubOAuthCallback {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: String,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct ConnectionQuery {
    connection_id: String,
}

#[derive(Deserialize)]
struct SaveRepositoriesRequest {
    connection_id: String,
    installation_id: u64,
    repositories: Vec<SaveRepository>,
}

#[derive(Deserialize)]
struct SaveRepository {
    repository_id: u64,
    full_name: String,
    read: bool,
    write: bool,
}

#[post("/oauth/start")]
async fn start_oauth(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GitHubOAuthState>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("GitHub App integration is not configured");
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let config = state
        .oauth
        .as_ref()
        .expect("enabled state has OAuth config");
    let nonce = Uuid::new_v4().simple().to_string();
    let url = match authorization_url(config, &nonce) {
        Ok(url) => url,
        Err(error) => {
            tracing::error!(%error, "could not create GitHub OAuth authorization URL");
            return HttpResponse::BadGateway().finish();
        }
    };
    let store = state
        .connections
        .as_ref()
        .expect("enabled state has connection store");
    if let Err(error) = store
        .begin_authorization(NewExternalAuthorization {
            user_id: owner,
            provider: "github".into(),
            state: nonce,
            // GitHub's authorization-code exchange does not use PKCE in this flow.
            // The shared provider-independent authorization store requires a verifier.
            pkce_verifier: Uuid::new_v4().to_string(),
            requested_scopes: vec!["github-app-user-authorization".into()],
            expires_at: Utc::now() + ChronoDuration::minutes(AUTHORIZATION_TTL_MINUTES),
        })
        .await
    {
        tracing::error!(%error, "could not persist GitHub OAuth state");
        return HttpResponse::InternalServerError().finish();
    }
    HttpResponse::Created().json(serde_json::json!({
        "authorization_url": url.to_string(),
        "installation_url": state.installation_url(),
        "expires_in_seconds": (AUTHORIZATION_TTL_MINUTES * 60) as u64
    }))
}

#[get("/oauth/callback")]
async fn oauth_callback(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GitHubOAuthState>,
    query: Query<GitHubOAuthCallback>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("GitHub App integration is not configured");
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let store = state
        .connections
        .as_ref()
        .expect("enabled state has connection store");
    let consumed = match store
        .consume_authorization("github", &query.state, Utc::now())
        .await
    {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(%error, "rejected GitHub OAuth callback state");
            return HttpResponse::BadRequest().body("Invalid or expired OAuth state");
        }
    };
    if consumed.user_id != owner {
        return HttpResponse::Forbidden().body("OAuth authorization belongs to another user");
    }
    if query.error.is_some() {
        return HttpResponse::BadRequest().body("GitHub authorization was not completed");
    }
    let Some(code) = query.code.as_ref().filter(|value| !value.trim().is_empty()) else {
        return HttpResponse::BadRequest().body("GitHub did not return an authorization code");
    };
    let config = state
        .oauth
        .as_ref()
        .expect("enabled state has OAuth config");
    let token = match exchange_code(config, code).await {
        Ok(token) => token,
        Err(error) => {
            tracing::warn!(%error, "GitHub OAuth code exchange failed");
            return HttpResponse::BadGateway().body("GitHub token exchange failed");
        }
    };
    let identity = match fetch_authenticated_user(&token.access_token).await {
        Ok(identity) => identity,
        Err(error) => {
            tracing::warn!(%error, "GitHub account identity verification failed");
            return HttpResponse::BadGateway().body("Could not verify GitHub account identity");
        }
    };
    // ExternalConnectionStore encrypts this credential at rest. GitHub user
    // tokens are used only for installation/repository discovery; agent tools
    // use short-lived installation tokens issued by the GitHub App.
    let connection = match store
        .create_connection(NewExternalConnection {
            owner_id: owner,
            provider: "github".into(),
            provider_subject: identity.id.to_string(),
            display_email: Some(identity.login.clone()),
            refresh_token: serde_json::to_string(&StoredGitHubUserCredential {
                access_token: token.access_token.clone(),
                refresh_token: token.refresh_token.clone(),
                access_token_expires_at: token
                    .expires_in
                    .map(|seconds| Utc::now().timestamp() + seconds as i64),
                refresh_token_expires_at: token
                    .refresh_token_expires_in
                    .map(|seconds| Utc::now().timestamp() + seconds as i64),
            })
            .expect("GitHub credential serialization is infallible"),
            granted_scopes: token
                .scope
                .split_whitespace()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        })
        .await
    {
        Ok(connection) => connection,
        Err(error) => {
            tracing::error!(%error, "could not persist GitHub connection");
            return HttpResponse::InternalServerError().finish();
        }
    };
    tracing::info!(audit_event = "github_connection_authorized", user_id = %owner, connection_id = %connection.id, github_login = %identity.login, "GitHub account connected");
    HttpResponse::Ok().content_type("text/html; charset=utf-8").body(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>GitHub connected</title></head><body><p>GitHub account connected. This window can be closed.</p><script>if(window.opener){window.opener.postMessage({type:"eme-github-oauth",status:"success"},window.location.origin);window.close();}</script></body></html>"#
    )
}

#[get("/connections")]
async fn list_connections(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GitHubOAuthState>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let connections = match state
        .connections
        .as_ref()
        .unwrap()
        .list_connections(owner)
        .await
    {
        Ok(values) => values,
        Err(error) => {
            tracing::error!(%error, "could not list GitHub connections");
            return HttpResponse::InternalServerError().finish();
        }
    };
    HttpResponse::Ok().json(
        connections
            .into_iter()
            .filter(|connection| connection.provider == "github")
            .map(|connection| GitHubConnectionResponse {
                id: connection.id.to_string(),
                login: connection
                    .display_email
                    .clone()
                    .unwrap_or_else(|| format!("GitHub account {}", connection.provider_subject)),
                status: format!("{:?}", connection.status).to_lowercase(),
                installation_url: state.installation_url(),
            })
            .collect::<Vec<_>>(),
    )
}

#[get("/installations")]
async fn list_installations(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GitHubOAuthState>,
    query: Query<ConnectionQuery>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let store = state.connections.as_ref().unwrap();
    let connection = match active_github_connection(store, owner, &query.connection_id).await {
        Ok(v) => v,
        Err(response) => return response,
    };
    let token = match user_access_token(&state, owner, &connection).await {
        Ok(v) => v,
        Err(response) => return response,
    };
    let client = match GitHubUserClient::new(token) {
        Ok(v) => v,
        Err(error) => {
            tracing::error!(%error, "could not create GitHub user client");
            return HttpResponse::BadGateway().finish();
        }
    };
    match client.installations().await {
        Ok(installations) => HttpResponse::Ok().json(
            installations
                .into_iter()
                .map(|installation| GitHubInstallationResponse {
                    id: installation.id,
                    account: installation.account.login,
                    repository_selection: installation.repository_selection,
                })
                .collect::<Vec<_>>(),
        ),
        Err(error) => {
            tracing::warn!(%error, "GitHub installation discovery failed");
            HttpResponse::BadGateway().finish()
        }
    }
}

#[get("/installations/{installation_id}/repositories")]
async fn list_installation_repositories(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GitHubOAuthState>,
    connection: Query<ConnectionQuery>,
    installation_id: PathParam<u64>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let store = state.connections.as_ref().unwrap();
    let connection = match active_github_connection(store, owner, &connection.connection_id).await {
        Ok(v) => v,
        Err(response) => return response,
    };
    let token = match user_access_token(&state, owner, &connection).await {
        Ok(v) => v,
        Err(response) => return response,
    };
    let client = match GitHubUserClient::new(token) {
        Ok(v) => v,
        Err(error) => {
            tracing::error!(%error, "could not create GitHub user client");
            return HttpResponse::BadGateway().finish();
        }
    };
    let installations = match client.installations().await {
        Ok(v) => v,
        Err(error) => {
            tracing::warn!(%error, "GitHub installation discovery failed");
            return HttpResponse::BadGateway().finish();
        }
    };
    if !installations
        .iter()
        .any(|installation| installation.id == *installation_id)
    {
        return HttpResponse::Forbidden()
            .body("Installation is not accessible to this GitHub account");
    }
    let remote = match client.installation_repositories(*installation_id).await {
        Ok(v) => v,
        Err(error) => {
            tracing::warn!(%error, "GitHub repository discovery failed");
            return HttpResponse::BadGateway().finish();
        }
    };
    let selected = match state
        .repositories
        .as_ref()
        .unwrap()
        .list_for_connection(owner, connection.id)
        .await
    {
        Ok(v) => v,
        Err(error) => {
            tracing::error!(%error, "could not load GitHub repository policy");
            return HttpResponse::InternalServerError().finish();
        }
    };
    HttpResponse::Ok().json(
        remote
            .into_iter()
            .map(|repository| {
                let policy = selected.iter().find(|item| {
                    item.repository_id == repository.id && item.installation_id == *installation_id
                });
                GitHubRepositoryResponse {
                    id: repository.id,
                    name: repository.name,
                    full_name: repository.full_name,
                    private: repository.private,
                    default_branch: repository.default_branch,
                    selected: policy.is_some_and(|item| item.read_enabled),
                    read_enabled: policy.is_some_and(|item| item.read_enabled),
                    write_enabled: policy.is_some_and(|item| item.write_enabled),
                }
            })
            .collect::<Vec<_>>(),
    )
}

#[put("/repositories")]
async fn save_repositories(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GitHubOAuthState>,
    body: Json<SaveRepositoriesRequest>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    if body.installation_id == 0 || body.repositories.len() > 1000 {
        return HttpResponse::BadRequest().body("Invalid installation or repository selection");
    }
    if body
        .repositories
        .iter()
        .any(|repo| repo.write && !repo.read)
    {
        return HttpResponse::BadRequest().body("Write access requires read access");
    }
    let store = state.connections.as_ref().unwrap();
    let connection = match active_github_connection(store, owner, &body.connection_id).await {
        Ok(v) => v,
        Err(response) => return response,
    };
    let token = match user_access_token(&state, owner, &connection).await {
        Ok(v) => v,
        Err(response) => return response,
    };
    let client = match GitHubUserClient::new(token) {
        Ok(v) => v,
        Err(error) => {
            tracing::error!(%error, "could not create GitHub user client");
            return HttpResponse::BadGateway().finish();
        }
    };
    let installations = match client.installations().await {
        Ok(v) => v,
        Err(error) => {
            tracing::warn!(%error, "GitHub installation discovery failed");
            return HttpResponse::BadGateway().finish();
        }
    };
    if !installations
        .iter()
        .any(|installation| installation.id == body.installation_id)
    {
        return HttpResponse::Forbidden()
            .body("Installation is not accessible to this GitHub account");
    }
    let remote = match client.installation_repositories(body.installation_id).await {
        Ok(v) => v,
        Err(error) => {
            tracing::warn!(%error, "GitHub repository discovery failed");
            return HttpResponse::BadGateway().finish();
        }
    };
    let mut selected = Vec::new();
    for requested in &body.repositories {
        let Some(repository) = remote.iter().find(|repository| {
            repository.id == requested.repository_id
                && repository
                    .full_name
                    .eq_ignore_ascii_case(&requested.full_name)
        }) else {
            return HttpResponse::BadRequest()
                .body("Repository selection contains an item outside this installation");
        };
        if requested.read {
            selected.push(GitHubRepositoryAccess {
                connection_id: connection.id,
                installation_id: body.installation_id,
                repository_id: repository.id,
                repository_full_name: repository.full_name.clone(),
                read_enabled: true,
                write_enabled: requested.write,
            });
        }
    }
    match state
        .repositories
        .as_ref()
        .unwrap()
        .replace_selection(owner, connection.id, body.installation_id, selected)
        .await
    {
        Ok(()) => {
            tracing::info!(audit_event = "github_repository_policy_updated", user_id = %owner, connection_id = %connection.id, installation_id = body.installation_id, selected_repository_count = body.repositories.iter().filter(|repo| repo.read).count(), "GitHub repository policy updated");
            HttpResponse::NoContent().finish()
        }
        Err(error) => {
            tracing::error!(%error, "could not persist GitHub repository policy");
            HttpResponse::InternalServerError().finish()
        }
    }
}

#[delete("/connections/{connection_id}")]
async fn disconnect(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GitHubOAuthState>,
    connection_id: PathParam<String>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().finish();
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let store = state.connections.as_ref().unwrap();
    let connection = match active_github_connection(store, owner, &connection_id).await {
        Ok(v) => v,
        Err(response) => return response,
    };
    let token = match user_access_token(&state, owner, &connection).await {
        Ok(v) => v,
        Err(response) => return response,
    };
    if let Err(error) = revoke_user_token(state.oauth.as_ref().unwrap(), &token).await {
        tracing::warn!(%error, "GitHub user token revocation failed");
        return HttpResponse::BadGateway()
            .body("GitHub token revocation failed; connection remains active");
    }
    if let Err(error) = store.revoke_connection(owner, connection.id).await {
        tracing::error!(%error, "could not revoke GitHub connection locally");
        return HttpResponse::InternalServerError().finish();
    }
    if let Err(error) = state
        .repositories
        .as_ref()
        .unwrap()
        .remove_connection(owner, connection.id)
        .await
    {
        tracing::error!(%error, "could not remove GitHub repository policies");
        return HttpResponse::InternalServerError().finish();
    }
    state
        .clients
        .remove_by_connection_installations(connection.id)
        .await;
    tracing::info!(audit_event = "github_connection_revoked", user_id = %owner, connection_id = %connection.id, "GitHub connection revoked");
    HttpResponse::NoContent().finish()
}

pub fn github_integrations_api() -> Scope {
    web::scope("/integrations/github")
        .service(start_oauth)
        .service(oauth_callback)
        .service(list_connections)
        .service(list_installations)
        .service(list_installation_repositories)
        .service(save_repositories)
        .service(disconnect)
}

// Installation tokens are cached only in memory and never persisted. A short
// safety margin prevents an expiring token from being handed to a tool call.
struct CachedInstallationClient {
    client: GitHubClient,
    expires_at: chrono::DateTime<Utc>,
    connection_id: ExternalConnectionId,
}

#[derive(Default)]
struct GitHubClientCache {
    clients: Mutex<HashMap<u64, CachedInstallationClient>>,
}

impl GitHubClientCache {
    async fn get_or_create(
        &self,
        app: &GitHubAppConfig,
        installation_id: u64,
        connection_id: ExternalConnectionId,
    ) -> Result<GitHubClient, github_tool::GitHubError> {
        let mut clients = self.clients.lock().await;
        if let Some(cached) = clients.get(&installation_id) {
            if cached.connection_id == connection_id
                && cached.expires_at > Utc::now() + ChronoDuration::seconds(60)
            {
                return Ok(cached.client.clone());
            }
        }
        let (client, token) = GitHubClient::for_installation(app, installation_id).await?;
        let expires_at = chrono::DateTime::parse_from_rfc3339(&token.expires_at)
            .map_err(|error| {
                github_tool::GitHubError::Configuration(format!(
                    "invalid GitHub token expiry: {error}"
                ))
            })?
            .with_timezone(&Utc);
        clients.insert(
            installation_id,
            CachedInstallationClient {
                client: client.clone(),
                expires_at,
                connection_id,
            },
        );
        Ok(client)
    }

    async fn remove_by_connection_installations(&self, connection_id: ExternalConnectionId) {
        self.clients
            .lock()
            .await
            .retain(|_, value| value.connection_id != connection_id);
    }
}

struct GitHubServerAccessProvider {
    app: GitHubAppConfig,
    connections: Arc<SqliteExternalConnectionStore>,
    repositories: Arc<SqliteGitHubRepositoryStore>,
    clients: Arc<GitHubClientCache>,
}

#[async_trait::async_trait]
impl GitHubAccessProvider for GitHubServerAccessProvider {
    async fn client_for_repository(
        &self,
        user_id: &str,
        repository: &str,
        write: bool,
    ) -> Result<GitHubClient, github_tool::GitHubError> {
        let owner = UserId::from_str(user_id).map_err(|_| {
            github_tool::GitHubError::Configuration("invalid EME user identity".into())
        })?;
        let selected = self
            .repositories
            .find_by_full_name(owner, repository)
            .await
            .map_err(|error| github_tool::GitHubError::Configuration(error.to_string()))?
            .into_iter()
            .filter(|entry| entry.read_enabled && (!write || entry.write_enabled))
            .collect::<Vec<_>>();
        if selected.len() != 1 {
            tracing::warn!(
                audit_event = "github_agent_access_denied",
                user_id,
                repository,
                write,
                matches = selected.len(),
                "GitHub repository access denied"
            );
            return Err(github_tool::GitHubError::Configuration(
                if selected.is_empty() {
                    "repository is not selected or the requested access is not granted".into()
                } else {
                    "repository is selected through multiple GitHub connections; remove the duplicate selection".into()
                },
            ));
        }
        let selected = &selected[0];
        let connection = self
            .connections
            .get_connection(owner, selected.connection_id)
            .await
            .map_err(|error| github_tool::GitHubError::Configuration(error.to_string()))?
            .filter(|connection| {
                connection.provider == "github"
                    && connection.status == ExternalConnectionStatus::Active
            })
            .ok_or_else(|| {
                github_tool::GitHubError::Configuration("GitHub connection is inactive".into())
            })?;
        self.clients
            .get_or_create(&self.app, selected.installation_id, connection.id)
            .await
    }
}

#[cfg(test)]
mod github_access_provider_tests {
    use super::*;
    use agent_storage::{ExternalConnectionStore, GitHubRepositoryAccess, NewExternalConnection};

    #[tokio::test]
    async fn repository_access_is_user_scoped_and_enforces_read_write_policy() {
        let path =
            std::env::temp_dir().join(format!("eme-github-access-{}.sqlite", Uuid::new_v4()));
        let connections = SqliteExternalConnectionStore::open(&path, [7_u8; 32]).unwrap();
        let repositories = SqliteGitHubRepositoryStore::open(&path).unwrap();
        let owner = UserId::new();
        let connection = connections
            .create_connection(NewExternalConnection {
                owner_id: owner,
                provider: "github".into(),
                provider_subject: "12345".into(),
                display_email: Some("octocat".into()),
                refresh_token: "encrypted-at-rest-by-store".into(),
                granted_scopes: vec![],
            })
            .await
            .unwrap();
        repositories
            .replace_selection(
                owner,
                connection.id,
                77,
                vec![GitHubRepositoryAccess {
                    connection_id: connection.id,
                    installation_id: 77,
                    repository_id: 9001,
                    repository_full_name: "octo/private-repo".into(),
                    read_enabled: true,
                    write_enabled: false,
                }],
            )
            .await
            .unwrap();

        let provider = GitHubServerAccessProvider {
            app: GitHubAppConfig::new("app-id", "invalid-until-used").unwrap(),
            connections: Arc::new(connections.clone()),
            repositories: Arc::new(repositories.clone()),
            clients: Arc::new(GitHubClientCache::default()),
        };

        let owner_id = owner.to_string();
        let write_result = provider
            .client_for_repository(&owner_id, "octo/private-repo", true)
            .await;
        assert!(write_result.is_err());
        assert!(
            write_result
                .err()
                .unwrap()
                .to_string()
                .contains("not selected")
        );

        let other_user_id = UserId::new().to_string();
        let other_user_result = provider
            .client_for_repository(&other_user_id, "octo/private-repo", false)
            .await;
        assert!(other_user_result.is_err());
        assert!(
            other_user_result
                .err()
                .unwrap()
                .to_string()
                .contains("not selected")
        );

        connections
            .revoke_connection(owner, connection.id)
            .await
            .unwrap();
        let revoked_result = provider
            .client_for_repository(&owner_id, "octo/private-repo", false)
            .await;
        assert!(revoked_result.is_err());
        assert!(
            revoked_result
                .err()
                .unwrap()
                .to_string()
                .contains("inactive")
        );

        drop(provider);
        drop(repositories);
        drop(connections);
        let _ = std::fs::remove_file(path);
    }
}
