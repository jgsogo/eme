//! MediaExternalConnectionLink type.

use super::*;

/// Link from a media profile to a credential stored by agent-storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaExternalConnectionLink {
    pub owner_id: UserId,
    #[serde(default)]
    pub family_id: Option<FamilyId>,
    pub profile_id: MediaProfileId,
    pub provider: String,
    pub external_connection_id: ExternalConnectionId,
    pub provider_subject: String,
    pub display_name: Option<String>,
    pub linked_at: DateTime<Utc>,
}
