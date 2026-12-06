//! Normalized availability state for a catalogue copy.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    Loaned,
    ReadingRoomOnly,
    Other,
    Unknown,
}
