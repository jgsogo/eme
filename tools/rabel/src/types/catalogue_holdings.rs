//! Copy-level availability information for a catalogue record.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::CopyHolding;

/// Copy-level availability is deliberately separate from bibliographic data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogueHoldings {
    pub copies: Vec<CopyHolding>,
    pub checked_at: DateTime<Utc>,
}
