//! Persistence contract for external provider connections and OAuth state.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::UserId;

use super::{
    ConsumedExternalAuthorization, ExternalConnection, ExternalConnectionId,
    ExternalConnectionStorageError, NewExternalAuthorization, NewExternalConnection,
};

#[async_trait]
pub trait ExternalConnectionStore: Send + Sync {
    async fn create_connection(
        &self,
        input: NewExternalConnection,
    ) -> Result<ExternalConnection, ExternalConnectionStorageError>;

    async fn get_connection(
        &self,
        owner: UserId,
        id: ExternalConnectionId,
    ) -> Result<Option<ExternalConnection>, ExternalConnectionStorageError>;

    /// Decrypt a refresh token for a trusted server-side provider operation.
    /// This must never be exposed through an HTTP response or agent tool.
    async fn refresh_token(
        &self,
        owner: UserId,
        id: ExternalConnectionId,
    ) -> Result<String, ExternalConnectionStorageError>;

    async fn list_connections(
        &self,
        owner: UserId,
    ) -> Result<Vec<ExternalConnection>, ExternalConnectionStorageError>;

    /// None preserves the existing encrypted refresh token.
    async fn update_credentials(
        &self,
        owner: UserId,
        id: ExternalConnectionId,
        token: Option<String>,
        scopes: Vec<String>,
    ) -> Result<ExternalConnection, ExternalConnectionStorageError>;

    async fn mark_connection_broken(
        &self,
        owner: UserId,
        id: ExternalConnectionId,
    ) -> Result<(), ExternalConnectionStorageError>;

    async fn revoke_connection(
        &self,
        owner: UserId,
        id: ExternalConnectionId,
    ) -> Result<(), ExternalConnectionStorageError>;

    async fn begin_authorization(
        &self,
        input: NewExternalAuthorization,
    ) -> Result<Uuid, ExternalConnectionStorageError>;

    /// Atomically consumes state and decrypts its PKCE verifier; a state succeeds once.
    async fn consume_authorization(
        &self,
        provider: &str,
        state: &str,
        now: DateTime<Utc>,
    ) -> Result<ConsumedExternalAuthorization, ExternalConnectionStorageError>;
}
