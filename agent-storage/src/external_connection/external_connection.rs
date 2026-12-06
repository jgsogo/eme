//! ExternalConnection domain type.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ExternalConnectionId(Uuid);
impl ExternalConnectionId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
