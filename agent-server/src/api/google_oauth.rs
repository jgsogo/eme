//! Authenticated Google account connection and OAuth callback endpoints.

mod connected_calendar_response;
mod connected_google_account;
mod google_o_auth_callback;
mod google_o_auth_state;
mod requested_access;
mod share_calendar_with_family_request;
mod start_google_o_auth_request;
mod start_google_o_auth_response;
mod update_connected_calendar_request;

use connected_calendar_response::ConnectedCalendarResponse;
use connected_google_account::ConnectedGoogleAccount;
use google_o_auth_callback::GoogleOAuthCallback;
pub use google_o_auth_state::GoogleOAuthState;
use requested_access::RequestedAccess;
use share_calendar_with_family_request::ShareCalendarWithFamilyRequest;
use start_google_o_auth_request::{RequestedService, StartGoogleOAuthRequest};
use start_google_o_auth_response::StartGoogleOAuthResponse;
use update_connected_calendar_request::UpdateConnectedCalendarRequest;

use std::{path::Path, str::FromStr, sync::Arc};

use actix_web::{
    HttpRequest, HttpResponse, Responder, Scope, delete, get, post,
    web::{self, Data, Json, Path as PathParam, Query},
};
use agent_service::{FamilyService, FamilyServiceError, GoogleCalendarAccessService};
use agent_storage::{
    CalendarAccessMode, CalendarFamilyAccess, ConnectedCalendarId, ConnectedCalendarStorageError,
    ConnectedCalendarStore, DiscoveredCalendar, ExternalConnectionId, ExternalConnectionStatus,
    ExternalConnectionStore, FamilyId, FileUserIdentityStore, NewExternalAuthorization,
    NewExternalConnection, SqliteConnectedCalendarStore, SqliteExternalConnectionStore, UserId,
    UserIdentityStore,
};
use chrono::{Duration, Utc};
use google_tool::{
    CalendarScope, GmailScope, GoogleCalendarRuntimeConfig, GoogleOAuthConfig,
    GoogleOAuthTokenManager, authorization_request, exchange_code, fetch_user_info,
    gmail_authorization_request, list_calendars_with_access_token,
};
use serde::{Deserialize, Serialize};

const AUTHORIZATION_TTL_MINUTES: i64 = 10;

impl GoogleOAuthState {
    pub fn from_env(data_dir: &Path) -> Result<Self, String> {
        let client_id = std::env::var("GOOGLE_OAUTH_CLIENT_ID").ok();
        let client_secret = std::env::var("GOOGLE_OAUTH_CLIENT_SECRET").ok();
        let redirect_uri = std::env::var("GOOGLE_OAUTH_REDIRECT_URI").ok();
        let encryption_key = std::env::var("EME_CREDENTIAL_ENCRYPTION_KEY").ok();
        let configured = [
            client_id.is_some(),
            client_secret.is_some(),
            redirect_uri.is_some(),
            encryption_key.is_some(),
        ];
        if configured.iter().all(|value| !*value) {
            return Ok(Self {
                config: None,
                store: None,
                calendar_store: None,
                token_manager: Arc::new(GoogleOAuthTokenManager::new()),
            });
        }
        if configured.iter().any(|value| !*value) {
            return Err("Google OAuth requires GOOGLE_OAUTH_CLIENT_ID, GOOGLE_OAUTH_CLIENT_SECRET, GOOGLE_OAUTH_REDIRECT_URI, and EME_CREDENTIAL_ENCRYPTION_KEY".to_owned());
        }
        let key = parse_encryption_key(encryption_key.as_deref().unwrap_or_default())?;
        let database_path = data_dir.join("external_connections.sqlite");
        let store = SqliteExternalConnectionStore::open(&database_path, key)
            .map_err(|error| format!("opening external connection storage: {error}"))?;
        let calendar_store = SqliteConnectedCalendarStore::open(&database_path)
            .map_err(|error| format!("opening connected calendar storage: {error}"))?;
        Ok(Self {
            config: Some(GoogleOAuthConfig {
                client_id: client_id.unwrap_or_default(),
                client_secret: client_secret.unwrap_or_default(),
                redirect_uri: redirect_uri.unwrap_or_default(),
            }),
            store: Some(store),
            calendar_store: Some(calendar_store),
            token_manager: Arc::new(GoogleOAuthTokenManager::new()),
        })
    }

    fn enabled(&self) -> bool {
        self.config.is_some() && self.store.is_some() && self.calendar_store.is_some()
    }

    /// Compose the trusted Google Calendar tool runtime from the same stores
    /// used by the authenticated OAuth and calendar-management endpoints.
    pub fn calendar_runtime(
        &self,
        families: Arc<FamilyService>,
    ) -> Option<GoogleCalendarRuntimeConfig> {
        let oauth = self.config.clone()?;
        let connections = self.store.clone()?;
        let calendars = self.calendar_store.clone()?;
        let connections = Arc::new(connections);
        let access = Arc::new(GoogleCalendarAccessService::new(
            Arc::new(calendars),
            connections.clone(),
            families,
        ));
        Some(GoogleCalendarRuntimeConfig::new(
            oauth,
            access,
            connections,
            self.token_manager.clone(),
        ))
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

impl From<RequestedAccess> for CalendarScope {
    fn from(value: RequestedAccess) -> Self {
        match value {
            RequestedAccess::ReadOnly => Self::ReadOnly,
            RequestedAccess::ReadWrite => Self::ReadWrite,
        }
    }
}

#[post("/oauth/start")]
async fn start_oauth(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    body: Json<StartGoogleOAuthRequest>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let user_id = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let config = state
        .config
        .as_ref()
        .expect("enabled state has OAuth config");
    let store = state.store.as_ref().expect("enabled state has storage");
    let access: CalendarScope = body.access.into();
    let (requested_scopes, pending) = match body.service {
        RequestedService::Calendar => {
            let scopes = match access {
                CalendarScope::ReadOnly => vec![
                    "https://www.googleapis.com/auth/calendar.calendarlist.readonly".to_owned(),
                    "https://www.googleapis.com/auth/calendar.events.readonly".to_owned(),
                    "openid".to_owned(),
                    "email".to_owned(),
                ],
                CalendarScope::ReadWrite => vec![
                    "https://www.googleapis.com/auth/calendar.calendarlist.readonly".to_owned(),
                    "https://www.googleapis.com/auth/calendar.events".to_owned(),
                    "openid".to_owned(),
                    "email".to_owned(),
                ],
            };
            let pending = authorization_request(config, access).map_err(|error| error.to_string());
            (scopes, pending)
        }
        RequestedService::Gmail => {
            let gmail_scope = match body.access {
                RequestedAccess::ReadOnly => GmailScope::ReadOnly,
                RequestedAccess::ReadWrite => GmailScope::ReadWrite,
            };
            let scopes = match gmail_scope {
                GmailScope::ReadOnly => vec![
                    "https://www.googleapis.com/auth/gmail.readonly".to_owned(),
                    "openid".to_owned(),
                    "email".to_owned(),
                ],
                GmailScope::ReadWrite => vec![
                    "https://www.googleapis.com/auth/gmail.modify".to_owned(),
                    "https://www.googleapis.com/auth/gmail.send".to_owned(),
                    "openid".to_owned(),
                    "email".to_owned(),
                ],
            };
            let pending =
                gmail_authorization_request(config, gmail_scope).map_err(|error| error.to_string());
            (scopes, pending)
        }
    };
    let pending = match pending {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(%error, "could not create Google OAuth request");
            return HttpResponse::BadGateway().finish();
        }
    };
    let expires_at = Utc::now() + Duration::minutes(AUTHORIZATION_TTL_MINUTES);
    if let Err(error) = store
        .begin_authorization(NewExternalAuthorization {
            user_id,
            provider: "google".to_owned(),
            state: pending.state,
            pkce_verifier: pending.pkce_verifier,
            requested_scopes,
            expires_at,
        })
        .await
    {
        tracing::error!(%error, "could not persist Google OAuth state");
        return HttpResponse::InternalServerError().finish();
    }
    HttpResponse::Created().json(StartGoogleOAuthResponse {
        authorization_url: pending.authorization_url.to_string(),
        expires_in_seconds: (AUTHORIZATION_TTL_MINUTES * 60) as u64,
    })
}

#[get("/oauth/callback")]
async fn oauth_callback(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    query: Query<GoogleOAuthCallback>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let user_id = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let store = state.store.as_ref().expect("enabled state has storage");
    let consumed = match store
        .consume_authorization("google", &query.state, Utc::now())
        .await
    {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(%error, "rejected Google OAuth callback state");
            return HttpResponse::BadRequest().body("Invalid or expired OAuth state");
        }
    };
    if consumed.user_id != user_id {
        return HttpResponse::Forbidden().body("OAuth authorization belongs to another user");
    }
    if query.error.is_some() {
        return HttpResponse::BadRequest().body("Google authorization was not completed");
    }
    let Some(code) = query.code.as_ref().filter(|value| !value.is_empty()) else {
        return HttpResponse::BadRequest().body("Google did not return an authorization code");
    };
    let config = state
        .config
        .as_ref()
        .expect("enabled state has OAuth config");
    let tokens = match exchange_code(config, code.clone(), consumed.pkce_verifier).await {
        Ok(tokens) => tokens,
        Err(error) => {
            tracing::warn!(%error, "Google OAuth code exchange failed");
            return HttpResponse::BadGateway().body("Google token exchange failed");
        }
    };
    let requested_gmail_read = consumed
        .requested_scopes
        .iter()
        .any(|scope| scope == "https://www.googleapis.com/auth/gmail.readonly");
    let requested_gmail_write = consumed
        .requested_scopes
        .iter()
        .any(|scope| scope == "https://www.googleapis.com/auth/gmail.modify");
    if requested_gmail_read
        && !tokens.scopes.iter().any(|scope| {
            scope == "https://www.googleapis.com/auth/gmail.readonly"
                || scope == "https://www.googleapis.com/auth/gmail.modify"
        })
    {
        return HttpResponse::Forbidden()
            .body("Google did not grant the requested Gmail read permission");
    }
    if requested_gmail_write
        && (!tokens
            .scopes
            .iter()
            .any(|scope| scope == "https://www.googleapis.com/auth/gmail.modify")
            || !tokens
                .scopes
                .iter()
                .any(|scope| scope == "https://www.googleapis.com/auth/gmail.send"))
    {
        return HttpResponse::Forbidden()
            .body("Google did not grant the requested Gmail write permissions");
    }
    let identity = match fetch_user_info(&tokens.access_token).await {
        Ok(identity) if identity.email_verified && !identity.sub.is_empty() => identity,
        Ok(_) => return HttpResponse::BadRequest().body("Google account identity is not verified"),
        Err(error) => {
            tracing::warn!(%error, "Google account identity verification failed");
            return HttpResponse::BadGateway().body("Could not verify Google account identity");
        }
    };
    let existing = match store.list_connections(user_id).await {
        Ok(connections) => connections.into_iter().find(|connection| {
            connection.provider == "google" && connection.provider_subject == identity.sub
        }),
        Err(error) => {
            tracing::error!(%error, "could not look up existing Google connection");
            return HttpResponse::InternalServerError().finish();
        }
    };
    // Google may omit a refresh token on subsequent consent grants. Reuse the
    // encrypted token only for this same verified provider subject.
    let refresh_token = match tokens.refresh_token.clone() {
        Some(token) => token,
        None => {
            let Some(existing) = existing
                .as_ref()
                .filter(|connection| connection.status == ExternalConnectionStatus::Active)
            else {
                return HttpResponse::Conflict()
                    .body("Google did not issue a refresh token for this new account");
            };
            match store.refresh_token(user_id, existing.id).await {
                Ok(token) => token,
                Err(error) => {
                    tracing::error!(%error, "could not recover existing Google refresh token");
                    return HttpResponse::InternalServerError().finish();
                }
            }
        }
    };
    let audit_action = if existing.is_some() {
        "reauthorize"
    } else {
        "connect"
    };
    let mut granted_scopes = tokens.scopes.clone();
    if consumed
        .requested_scopes
        .iter()
        .any(|scope| scope.starts_with("https://www.googleapis.com/auth/gmail."))
    {
        granted_scopes.retain(|scope| !scope.starts_with("eme:gmail:"));
        let access_marker = if consumed
            .requested_scopes
            .iter()
            .any(|scope| scope == "https://www.googleapis.com/auth/gmail.modify")
        {
            "eme:gmail:read_write"
        } else {
            "eme:gmail:read_only"
        };
        granted_scopes.push(access_marker.to_owned());
    } else if let Some(existing) = existing.as_ref() {
        granted_scopes.extend(
            existing
                .granted_scopes
                .iter()
                .filter(|scope| scope.starts_with("eme:gmail:"))
                .cloned(),
        );
    }
    let granted_scope_count = granted_scopes.len();
    let connection = match store
        .create_connection(NewExternalConnection {
            owner_id: user_id,
            provider: "google".to_owned(),
            provider_subject: identity.sub.clone(),
            display_email: Some(identity.email.clone()),
            refresh_token,
            granted_scopes: granted_scopes.clone(),
        })
        .await
    {
        Ok(connection) => connection,
        Err(agent_storage::ExternalConnectionStorageError::AlreadyExists) => {
            let Some(existing) = existing else {
                return HttpResponse::Conflict().body("This Google account is already connected");
            };
            match store
                .update_credentials(user_id, existing.id, tokens.refresh_token, granted_scopes)
                .await
            {
                Ok(connection) => connection,
                Err(error) => {
                    tracing::error!(%error, "could not update existing Google connection");
                    return HttpResponse::InternalServerError().finish();
                }
            }
        }
        Err(error) => {
            tracing::error!(%error, "could not persist Google account connection");
            return HttpResponse::InternalServerError().finish();
        }
    };
    state.token_manager.invalidate(connection.id).await;
    tracing::info!(audit_event = "google_connection_authorized", action = audit_action, user_id = %user_id, connection_id = %connection.id, granted_scope_count, "Google account connection authorized");
    HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(
            r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Google Calendar connected</title></head>
<body>
<p>Google Calendar connected. This window should close automatically.</p>
<script>
if (window.opener) {
  window.opener.postMessage({ type: "eme-google-oauth", status: "success" }, window.location.origin);
  window.close();
}
</script>
</body>
</html>"#,
        )
}

#[get("/connections")]
async fn list_connections(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let user_id = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match state
        .store
        .as_ref()
        .expect("enabled state has storage")
        .list_connections(user_id)
        .await
    {
        Ok(connections) => HttpResponse::Ok().json(
            connections
                .into_iter()
                .map(|connection| {
                    let gmail_access = connection
                        .granted_scopes
                        .iter()
                        .find(|scope| scope.starts_with("eme:gmail:"))
                        .map(|scope| {
                            if scope == "eme:gmail:read_write" {
                                "read_write"
                            } else {
                                "read_only"
                            }
                            .to_owned()
                        });
                    ConnectedGoogleAccount {
                        id: connection.id,
                        email: connection.display_email,
                        scopes: connection
                            .granted_scopes
                            .iter()
                            .filter(|scope| scope.starts_with("https://"))
                            .cloned()
                            .collect(),
                        gmail_access,
                        status: connection.status,
                        updated_at: connection.updated_at,
                    }
                })
                .collect::<Vec<_>>(),
        ),
        Err(error) => {
            tracing::error!(%error, "could not list Google account connections");
            HttpResponse::InternalServerError().finish()
        }
    }
}

#[post("/connections/{connection_id}/test")]
async fn test_connection(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    connection_id: PathParam<String>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let connection_id = match ExternalConnectionId::from_str(&connection_id) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().body("Invalid connection ID"),
    };
    let store = state
        .store
        .as_ref()
        .expect("enabled state has connection storage");
    let connection = match store.get_connection(owner, connection_id).await {
        Ok(Some(connection))
            if connection.provider == "google"
                && connection.status == ExternalConnectionStatus::Active =>
        {
            connection
        }
        Ok(_) => return HttpResponse::NotFound().body("Active Google connection not found"),
        Err(error) => {
            tracing::error!(%error, "could not inspect Google connection for health check");
            return HttpResponse::InternalServerError().body("Could not load Google connection");
        }
    };
    let refresh_token = match store.refresh_token(owner, connection_id).await {
        Ok(token) => token,
        Err(error) => {
            tracing::error!(%error, connection_id = %connection.id, "could not load Google credential for health check");
            return HttpResponse::InternalServerError().body("Could not load Google credentials");
        }
    };
    let config = state
        .config
        .as_ref()
        .expect("enabled state has OAuth config");
    let access_token = match state
        .token_manager
        .refresh_access_token(connection_id, config, &refresh_token)
        .await
    {
        Ok(token) => token,
        Err(error) => {
            let detail = error.to_string();
            let permanent = [
                "invalid_grant",
                "invalid credentials",
                "token has been expired",
                "token expired",
                "revoked",
            ]
            .iter()
            .any(|marker| detail.to_ascii_lowercase().contains(marker));
            if permanent {
                if let Err(mark_error) = store.mark_connection_broken(owner, connection_id).await {
                    tracing::error!(%mark_error, connection_id = %connection.id, "could not mark Google connection as broken");
                }
            }
            tracing::warn!(%error, permanent, connection_id = %connection.id, "Google OAuth health check failed");
            return HttpResponse::BadGateway()
                .body(format!("Google authentication failed: {error}"));
        }
    };
    let has_calendar_scope = connection.granted_scopes.iter().any(|scope| {
        matches!(
            scope.as_str(),
            "https://www.googleapis.com/auth/calendar.events.readonly"
                | "https://www.googleapis.com/auth/calendar.events"
                | "https://www.googleapis.com/auth/calendar"
                | "https://www.googleapis.com/auth/calendar.readonly"
        )
    });
    if !has_calendar_scope {
        let has_gmail_scope = connection
            .granted_scopes
            .iter()
            .any(|scope| scope.starts_with("https://www.googleapis.com/auth/gmail."));
        return if has_gmail_scope {
            HttpResponse::Ok().json(serde_json::json!({
                "success": true,
                "message": "Google authentication is working. Gmail access is configured; Calendar has not been connected.",
                "gmail_access": connection.granted_scopes.iter()
                    .find(|scope| scope.starts_with("eme:gmail:"))
                    .map(|scope| if scope == "eme:gmail:read_write" { "read_write" } else { "read_only" })
            }))
        } else {
            HttpResponse::Conflict()
                .body("This Google account has no Calendar or Gmail permissions")
        };
    }
    match list_calendars_with_access_token(&access_token).await {
        Ok(calendars) => HttpResponse::Ok().json(serde_json::json!({
            "success": true,
            "message": format!(
                "Google Calendar is working. {} calendar(s) accessible.",
                calendars.len()
            ),
            "calendar_count": calendars.len(),
        })),
        Err(error) => {
            let detail = error.to_string();
            if detail.contains("401") || detail.to_ascii_lowercase().contains("unauthorized") {
                if let Err(mark_error) = store.mark_connection_broken(owner, connection_id).await {
                    tracing::error!(%mark_error, connection_id = %connection.id, "could not mark Google connection as broken");
                }
            }
            tracing::warn!(%error, connection_id = %connection.id, "Google Calendar API health check failed");
            HttpResponse::BadGateway().body(format!("Google Calendar API check failed: {error}"))
        }
    }
}

#[delete("/connections/{connection_id}")]
async fn disconnect(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    connection_id: PathParam<String>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let user_id = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let id = match ExternalConnectionId::from_str(&connection_id) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().body("Invalid connection ID"),
    };
    let store = state.store.as_ref().expect("enabled state has storage");
    match store.get_connection(user_id, id).await {
        Ok(Some(connection)) if connection.status == ExternalConnectionStatus::Active => {}
        Ok(_) => return HttpResponse::NotFound().finish(),
        Err(error) => {
            tracing::error!(%error, "could not inspect Google connection before disconnect");
            return HttpResponse::InternalServerError().finish();
        }
    }
    let refresh_token = match store.refresh_token(user_id, id).await {
        Ok(token) => token,
        Err(agent_storage::ExternalConnectionStorageError::NotFound) => {
            return HttpResponse::NotFound().finish();
        }
        Err(error) => {
            tracing::error!(%error, "could not load Google credential for revocation");
            return HttpResponse::InternalServerError().finish();
        }
    };
    if let Err(error) = store.revoke_connection(user_id, id).await {
        tracing::error!(%error, "could not revoke local Google connection");
        return HttpResponse::InternalServerError().finish();
    }
    state.token_manager.invalidate(id).await;
    tracing::info!(audit_event = "google_connection_disconnected", user_id = %user_id, connection_id = %id, "Google account connection disconnected");
    // Local access is disabled first and remains disabled even if Google's
    // revocation endpoint is temporarily unavailable.
    if let Err(error) = google_tool::revoke_token(&refresh_token).await {
        tracing::warn!(%error, "local Google connection revoked, but provider token revocation failed");
    }
    HttpResponse::NoContent().finish()
}

impl From<agent_storage::ConnectedCalendar> for ConnectedCalendarResponse {
    fn from(calendar: agent_storage::ConnectedCalendar) -> Self {
        Self {
            id: calendar.id,
            display_name: calendar.display_name,
            time_zone: calendar.time_zone,
            provider_access_role: calendar.provider_access_role,
            selected: calendar.selected,
            access_mode: calendar.access_mode,
            family_id: calendar.family_id,
            family_access: calendar.family_access,
        }
    }
}

fn calendar_storage_error(error: ConnectedCalendarStorageError) -> HttpResponse {
    match error {
        ConnectedCalendarStorageError::ConnectionNotFound
        | ConnectedCalendarStorageError::CalendarNotFound => HttpResponse::NotFound().finish(),
        ConnectedCalendarStorageError::InsufficientScopes => HttpResponse::Conflict()
            .body("The connected Google account has not granted calendar write access"),
        ConnectedCalendarStorageError::EmptyProviderCalendarId => {
            HttpResponse::BadRequest().finish()
        }
        ConnectedCalendarStorageError::FamilyShareRequiresSelected => {
            HttpResponse::Conflict().body("Select the calendar before sharing it")
        }
        ConnectedCalendarStorageError::FamilyWriteRequiresOwnerWrite => {
            HttpResponse::Conflict().body("Contributor sharing requires owner read/write access")
        }
        ConnectedCalendarStorageError::Backend(error) => {
            tracing::error!(%error, "connected calendar storage failed");
            HttpResponse::InternalServerError().finish()
        }
    }
}

#[get("/connections/{connection_id}/calendars")]
async fn list_connected_calendars(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    connection_id: PathParam<String>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let connection_id = match ExternalConnectionId::from_str(&connection_id) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().body("Invalid connection ID"),
    };
    let calendars = state
        .calendar_store
        .as_ref()
        .expect("enabled state has calendar storage")
        .list_for_connection(owner, connection_id)
        .await;
    match calendars {
        Ok(calendars) => HttpResponse::Ok().json(
            calendars
                .into_iter()
                .map(ConnectedCalendarResponse::from)
                .collect::<Vec<_>>(),
        ),
        Err(error) => calendar_storage_error(error),
    }
}

#[post("/connections/{connection_id}/calendars/sync")]
async fn sync_connected_calendars(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    connection_id: PathParam<String>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let connection_id = match ExternalConnectionId::from_str(&connection_id) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().body("Invalid connection ID"),
    };
    let store = state
        .store
        .as_ref()
        .expect("enabled state has connection storage");
    let connection = match store.get_connection(owner, connection_id).await {
        Ok(Some(connection))
            if connection.provider == "google"
                && connection.status == ExternalConnectionStatus::Active =>
        {
            connection
        }
        Ok(_) => return HttpResponse::NotFound().finish(),
        Err(error) => {
            tracing::error!(%error, "could not inspect Google connection for calendar sync");
            return HttpResponse::InternalServerError().finish();
        }
    };
    let refresh_token = match store.refresh_token(owner, connection_id).await {
        Ok(token) => token,
        Err(error) => {
            tracing::error!(%error, "could not load Google credential for calendar sync");
            return HttpResponse::InternalServerError().finish();
        }
    };
    let config = state
        .config
        .as_ref()
        .expect("enabled state has OAuth config");
    let token = match state
        .token_manager
        .refresh_access_token(connection_id, config, &refresh_token)
        .await
    {
        Ok(token) => token,
        Err(error) => {
            tracing::warn!(%error, connection_id = %connection.id, "Google Calendar token refresh failed during discovery");
            return HttpResponse::BadGateway().body("Google Calendar token refresh failed");
        }
    };
    let discovered = match list_calendars_with_access_token(&token).await {
        Ok(calendars) => calendars
            .into_iter()
            .map(|calendar| DiscoveredCalendar {
                provider_calendar_id: calendar.id,
                display_name: calendar.summary,
                time_zone: calendar.time_zone,
                provider_access_role: calendar.access_role,
            })
            .collect(),
        Err(error) => {
            tracing::warn!(%error, connection_id = %connection.id, "Google Calendar discovery failed");
            return HttpResponse::BadGateway().body("Google Calendar discovery failed");
        }
    };
    let calendars = state
        .calendar_store
        .as_ref()
        .expect("enabled state has calendar storage")
        .sync_discovered(owner, connection_id, discovered)
        .await;
    match calendars {
        Ok(calendars) => {
            tracing::info!(audit_event = "google_calendars_synchronized", user_id = %owner, connection_id = %connection_id, calendar_count = calendars.len(), "Google calendars synchronized");
            HttpResponse::Ok().json(
                calendars
                    .into_iter()
                    .map(ConnectedCalendarResponse::from)
                    .collect::<Vec<_>>(),
            )
        }
        Err(error) => calendar_storage_error(error),
    }
}

#[actix_web::patch("/calendars/{calendar_id}")]
async fn update_connected_calendar(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    calendar_id: PathParam<String>,
    body: Json<UpdateConnectedCalendarRequest>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    if body.selected.is_none() && body.access_mode.is_none() {
        return HttpResponse::BadRequest().body("At least one calendar setting must be supplied");
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let calendar_id = match ConnectedCalendarId::from_str(&calendar_id) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().body("Invalid calendar ID"),
    };
    let calendar = state
        .calendar_store
        .as_ref()
        .expect("enabled state has calendar storage")
        .update(owner, calendar_id, body.selected, body.access_mode)
        .await;
    match calendar {
        Ok(calendar) => {
            tracing::info!(audit_event = "google_calendar_permissions_updated", user_id = %owner, calendar_id = %calendar.id, selected = calendar.selected, access_mode = ?calendar.access_mode, "Google Calendar permissions updated");
            HttpResponse::Ok().json(ConnectedCalendarResponse::from(calendar))
        }
        Err(error) => calendar_storage_error(error),
    }
}

fn family_sharing_error(error: FamilyServiceError) -> HttpResponse {
    match error {
        FamilyServiceError::NotFound | FamilyServiceError::NotMember => {
            HttpResponse::NotFound().finish()
        }
        FamilyServiceError::Forbidden => HttpResponse::Forbidden().finish(),
        other => {
            tracing::error!(%other, "could not validate family membership for calendar sharing");
            HttpResponse::InternalServerError().finish()
        }
    }
}

#[actix_web::put("/calendars/{calendar_id}/family-sharing")]
async fn share_calendar_with_family(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    families: Data<Arc<FamilyService>>,
    calendar_id: PathParam<String>,
    body: Json<ShareCalendarWithFamilyRequest>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let calendar_id = match ConnectedCalendarId::from_str(&calendar_id) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().body("Invalid calendar ID"),
    };
    let family_id = match FamilyId::from_str(&body.family_id) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().body("Invalid family ID"),
    };
    // Sharing can only be configured with a family the calendar owner currently belongs to.
    if let Err(error) = families.context_for_member(owner, family_id).await {
        return family_sharing_error(error);
    }
    let calendar = state
        .calendar_store
        .as_ref()
        .expect("enabled state has calendar storage")
        .share_with_family(owner, calendar_id, family_id, body.access)
        .await;
    match calendar {
        Ok(calendar) => {
            tracing::info!(audit_event = "google_calendar_shared_with_family", user_id = %owner, calendar_id = %calendar.id, family_id = %family_id, access = ?body.access, "Google Calendar family sharing updated");
            HttpResponse::Ok().json(ConnectedCalendarResponse::from(calendar))
        }
        Err(error) => calendar_storage_error(error),
    }
}

#[actix_web::delete("/calendars/{calendar_id}/family-sharing")]
async fn unshare_calendar_from_family(
    request: HttpRequest,
    auth: Data<crate::auth::TelegramAuth>,
    identities: Data<Arc<FileUserIdentityStore>>,
    state: Data<GoogleOAuthState>,
    calendar_id: PathParam<String>,
) -> impl Responder {
    if !state.enabled() {
        return HttpResponse::ServiceUnavailable().body("Google OAuth is not configured");
    }
    let owner = match current_user_id(&request, &auth, &identities) {
        Ok(id) => id,
        Err(response) => return response,
    };
    let calendar_id = match ConnectedCalendarId::from_str(&calendar_id) {
        Ok(id) => id,
        Err(_) => return HttpResponse::BadRequest().body("Invalid calendar ID"),
    };
    let calendar_store = state
        .calendar_store
        .as_ref()
        .expect("enabled state has calendar storage");
    let previous_family_id = match calendar_store.get_selected(calendar_id).await {
        Ok(Some(calendar)) => calendar.family_id,
        Ok(None) => None,
        Err(error) => return calendar_storage_error(error),
    };
    let calendar = calendar_store.unshare_from_family(owner, calendar_id).await;
    match calendar {
        Ok(calendar) => {
            tracing::info!(audit_event = "google_calendar_unshared_from_family", user_id = %owner, calendar_id = %calendar.id, family_id = ?previous_family_id, "Google Calendar family sharing removed");
            HttpResponse::Ok().json(ConnectedCalendarResponse::from(calendar))
        }
        Err(error) => calendar_storage_error(error),
    }
}

pub fn google_integrations_api() -> Scope {
    web::scope("/integrations/google")
        .service(start_oauth)
        .service(oauth_callback)
        .service(list_connections)
        .service(test_connection)
        .service(disconnect)
        .service(list_connected_calendars)
        .service(sync_connected_calendars)
        .service(update_connected_calendar)
        .service(share_calendar_with_family)
        .service(unshare_calendar_from_family)
}

#[cfg(test)]
mod tests {
    use super::parse_encryption_key;

    #[test]
    fn parses_exactly_32_bytes_of_hex_key_material() {
        assert_eq!(parse_encryption_key(&"ab".repeat(32)).unwrap(), [0xab; 32]);
        assert!(parse_encryption_key("abcd").is_err());
        assert!(parse_encryption_key(&"xz".repeat(32)).is_err());
    }
}
