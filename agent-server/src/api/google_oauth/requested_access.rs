//! RequestedAccess API type.

use super::*;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RequestedAccess {
    ReadOnly,
    ReadWrite,
}
