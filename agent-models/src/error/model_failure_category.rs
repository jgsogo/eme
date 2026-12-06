//! Classification used to decide whether model routing may try another candidate.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFailureCategory {
    RateLimited,
    QuotaExceeded,
    Transient,
    CandidateUnavailable,
    Permanent,
}
