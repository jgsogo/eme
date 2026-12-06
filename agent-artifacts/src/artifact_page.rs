//! Backend-independent pagination types for payload-free artifact discovery.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{ArtifactDescriptor, ArtifactError, ArtifactId};

pub const MAX_ARTIFACT_PAGE_SIZE: usize = 100;

/// Stable keyset position for descending artifact discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactPagePosition {
    pub created_at: DateTime<Utc>,
    pub artifact_id: ArtifactId,
}

/// Validated filters and page position for one authorized artifact scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactPageQuery {
    pub limit: usize,
    pub type_id: Option<String>,
    /// Inclusive lower bound.
    pub created_after: Option<DateTime<Utc>>,
    /// Exclusive upper bound.
    pub created_before: Option<DateTime<Utc>>,
    /// Continue strictly after this row in descending order.
    pub after: Option<ArtifactPagePosition>,
}

impl ArtifactPageQuery {
    pub fn validate(&self) -> Result<(), ArtifactError> {
        if !(1..=MAX_ARTIFACT_PAGE_SIZE).contains(&self.limit) {
            return Err(ArtifactError::InvalidMetadata(format!(
                "artifact page limit must be between 1 and {MAX_ARTIFACT_PAGE_SIZE}"
            )));
        }
        if self
            .type_id
            .as_ref()
            .is_some_and(|value| value.trim().is_empty() || value.len() > 128)
        {
            return Err(ArtifactError::InvalidMetadata(
                "artifact type filter must contain 1 to 128 bytes".into(),
            ));
        }
        if self
            .created_after
            .as_ref()
            .zip(self.created_before.as_ref())
            .is_some_and(|(after, before)| after >= before)
        {
            return Err(ArtifactError::InvalidMetadata(
                "created_after must be earlier than created_before".into(),
            ));
        }
        Ok(())
    }
}

/// One payload-free page of artifact descriptors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactPage {
    pub artifacts: Vec<ArtifactDescriptor>,
    pub has_more: bool,
}
