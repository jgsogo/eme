//! ExternalConnectionStore domain type.

use super::*;

#[async_trait]
pub trait ExternalConnectionStore: Send + Sync {
    async fn create_connection(
        &self,
        pub(super) input: NewExternalConnection,
    ) -> Result<ExternalConnection, ExternalConnectionStorageError>;
    async fn get_connection(
        &self,
        pub(super) owner: UserId,
        pub(super) id: ExternalConnectionId,
    ) -> Result<Option<ExternalConnection>, ExternalConnectionStorageError>;
    /// Decrypt a refresh token for a trusted server-side provider operation.
    /// This must never be exposed through an HTTP response or agent tool.
    async fn refresh_token(
        &self,
        pub(super) owner: UserId,
        pub(super) id: ExternalConnectionId,
    ) -> Result<String, ExternalConnectionStorageError>;
    async fn list_connections(
        &self,
        pub(super) owner: UserId,
    ) -> Result<Vec<ExternalConnection>, ExternalConnectionStorageError>;
    /// None preserves the existing encrypted refresh token.
    async fn update_credentials(
        &self,
        pub(super) owner: UserId,
        pub(super) id: ExternalConnectionId,
        pub(super) token: Option<String>,
        pub(super) scopes: Vec<String>,
    ) -> Result<ExternalConnection, ExternalConnectionStorageError>;
    async fn mark_connection_broken(
        &self,
        pub(super) owner: UserId,
        pub(super) id: ExternalConnectionId,
    ) -> Result<(), ExternalConnectionStorageError>;
    async fn revoke_connection(
        &self,
        pub(super) owner: UserId,
        pub(super) id: ExternalConnectionId,
    ) -> Result<(), ExternalConnectionStorageError>;
    async fn begin_authorization(
        &self,
        pub(super) input: NewExternalAuthorization,
    ) -> Result<Uuid, ExternalConnectionStorageError>;
    /// Atomically consumes state and decrypts its PKCE verifier; a state succeeds once.
    async fn consume_authorization(
        &self,
        pub(super) provider: &str,
        pub(super) state: &str,
        pub(super) now: DateTime<Utc>,
    ) -> Result<ConsumedExternalAuthorization, ExternalConnectionStorageError>;
}
