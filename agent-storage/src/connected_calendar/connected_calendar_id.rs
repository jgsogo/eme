//! ConnectedCalendarId domain type.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConnectedCalendarId(pub(super) Uuid);

impl ConnectedCalendarId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
