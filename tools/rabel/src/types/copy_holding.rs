//! Availability and location details for one physical copy.

use serde::{Deserialize, Serialize};

use super::Availability;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopyHolding {
    pub library: Option<String>,
    pub signature: Option<String>,
    pub location: Option<String>,
    pub material: Option<String>,
    pub availability: Availability,
    /// Compact text from the catalogue's copy row, retained when the OPAC
    /// exposes fields whose labels vary between installations.
    pub catalogue_note: Option<String>,
}
