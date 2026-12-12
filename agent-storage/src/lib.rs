//! Persistence contracts and storage backends for the EME agent platform.
//!
//! This crate defines the storage-facing domain types and contracts used by
//! conversations, runs, checkpoints, families, identities, external connections,
//! and usage records. It also provides in-memory and SQLite implementations
//! used by the platform's services.
//!
//! Service orchestration and agent execution belong to the service and runtime
//! crates; this crate is responsible for persistence models, storage interfaces,
//! and their concrete backends.

mod connected_calendar;
mod contracts;
mod conversation;
mod external_connection;
mod family;
mod family_invitation;
mod family_invitation_memory;
mod family_memory;
mod github_repository_access;
mod identity;
mod memory;
mod sqlite_artifact;
mod sqlite_conversation;
mod sqlite_execution;
mod sqlite_family;
mod sqlite_model_catalog_overrides;

pub use connected_calendar::{
    CalendarAccessMode, CalendarFamilyAccess, ConnectedCalendar, ConnectedCalendarId,
    ConnectedCalendarStorageError, ConnectedCalendarStore, DiscoveredCalendar,
    SqliteConnectedCalendarStore,
};
pub use contracts::{
    CheckpointStore, ConversationMessageStore, ExecutionCheckpoint, ExecutionStore,
    ModelCatalogOverrideStore, RunEventStore, RunStore, StorageError, StoredMessage, StoredRun,
    StoredRunEvent, StoredRunStatus, TaskRunStore, UsageStore,
};
pub use conversation::{Conversation, ConversationId, ConversationStore, ConversationStoreError};
pub use external_connection::{
    ConsumedExternalAuthorization, CredentialCipher, ExternalConnection, ExternalConnectionId,
    ExternalConnectionStatus, ExternalConnectionStorageError, ExternalConnectionStore,
    NewExternalAuthorization, NewExternalConnection, SqliteExternalConnectionStore,
};
pub use family::{
    Family, FamilyId, FamilyMember, FamilyRelationship, FamilyRole, FamilyStorageError, FamilyStore,
};
pub use family_invitation::{
    FamilyInvitation, FamilyInvitationStore, FamilyInvitationSummary, InvitationStorageError,
    InvitationTargetIdentity, InvitationToken,
};
pub use family_invitation_memory::InMemoryFamilyInvitationStore;
pub use family_memory::InMemoryFamilyStore;
pub use github_repository_access::{
    GitHubRepositoryAccess, GitHubRepositoryAccessError, SqliteGitHubRepositoryStore,
};
pub use identity::{
    FileUserIdentityStore, IdentityStoreError, InMemoryUserIdentityStore, User, UserId,
    UserIdentity, UserIdentityStore,
};
pub use memory::InMemoryStorage;
pub use sqlite_artifact::SqliteArtifactStore;
pub use sqlite_conversation::{LegacyImportReport, SqliteConversationStore};
pub use sqlite_execution::SqliteExecutionStore;
pub use sqlite_family::SqliteFamilyStore;
pub use sqlite_model_catalog_overrides::SqliteModelCatalogOverrideStore;
