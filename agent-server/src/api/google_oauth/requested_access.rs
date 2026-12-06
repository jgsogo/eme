//! RequestedAccess API type.

use super::*;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RequestedAccess {
    ReadOnly,
    ReadWrite,
}
