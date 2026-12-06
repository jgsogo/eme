//! Stable identifier for a persisted external connection.
use serde::{Deserialize, Serialize};
use uuid::Uuid;
const NONCE_LEN: usize = 12;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ExternalConnectionId(pub(super) Uuid);
impl ExternalConnectionId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
