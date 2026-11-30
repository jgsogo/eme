//! Trust and validation state assigned by trusted host or tool code.

use serde::{Deserialize, Serialize};

/// Trust/validation state assigned by trusted host or tool code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactValidation {
    Unverified,
    Validated,
    Invalid,
}

