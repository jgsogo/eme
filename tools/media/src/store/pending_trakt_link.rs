//! PendingTraktLink type.

use super::*;

/// Pending profile association carried through a provider OAuth callback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingTraktLink {
    pub owner_id: UserId,
    #[serde(default)]
    pub family_id: Option<FamilyId>,
    pub profile_id: MediaProfileId,
}
