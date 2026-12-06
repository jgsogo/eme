//! Minimum EME permission requested from Google.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarScope {
    ReadOnly,
    ReadWrite,
}
