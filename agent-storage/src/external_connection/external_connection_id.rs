//! ExternalConnectionId domain type.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ExternalConnectionId(pub(super) Uuid);
