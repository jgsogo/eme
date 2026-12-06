//! TaskRequest API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct TaskRequest {
    pub(super) name: String,
    #[serde(default)]
    pub(super) description: String,
    pub(super) agent: String,
    pub(super) prompt: String,
    #[serde(default)]
    pub(super) schedule: Option<String>,
    #[serde(default)]
    pub(super) at: Option<DateTime<FixedOffset>>,
    #[serde(default)]
    pub(super) timezone: Option<String>,
    #[serde(default)]
    pub(super) family_id: Option<FamilyId>,
    #[serde(default = "default_enabled")]
    pub(super) enabled: bool,
}
