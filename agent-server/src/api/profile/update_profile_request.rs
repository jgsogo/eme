//! UpdateProfileRequest API type.

use super::*;

#[derive(Deserialize)]
pub(super) struct UpdateProfileRequest {
    pub(super) display_name: Option<String>,
    pub(super) timezone: Option<String>,
    pub(super) one_shot_agent: Option<String>,
    pub(super) one_shot_family_id: Option<String>,
    pub(super) one_shot_prompt: Option<String>,
}
