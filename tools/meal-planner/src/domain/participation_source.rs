//! Source of a configured meal arrangement.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipationSource {
    RecurringRule,
    DateException,
}
