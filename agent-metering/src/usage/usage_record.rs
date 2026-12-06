//! UsageRecord domain type.

use super::*;

/// Immutable accounting input for one model invocation.
///
/// Every retry/fallback attempt has its own invocation ID. This makes usage
/// aggregation additive and prevents a successful retry from hiding a billable
/// failed attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub invocation_id: Uuid,
    pub run_id: Uuid,
    pub iteration: u32,
    pub agent: String,
    pub principal_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub outcome: InvocationOutcome,
    pub usage: UsageDimensions,
    #[serde(default)]
    pub reported_cost: Option<ReportedCost>,
    pub occurred_at: DateTime<Utc>,
}

impl UsageRecord {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        invocation_id: Uuid,
        run_id: Uuid,
        iteration: u32,
        agent: impl Into<String>,
        principal_id: Option<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
        outcome: InvocationOutcome,
        usage: UsageDimensions,
        occurred_at: DateTime<Utc>,
    ) -> Result<Self, UsageRecordError> {
        let agent = agent.into();
        let provider = provider.into();
        let model = model.into();
        if agent.trim().is_empty() {
            return Err(UsageRecordError::EmptyAttribution("agent"));
        }
        if provider.trim().is_empty() {
            return Err(UsageRecordError::EmptyAttribution("provider"));
        }
        if model.trim().is_empty() {
            return Err(UsageRecordError::EmptyAttribution("model"));
        }
        Ok(Self {
            invocation_id,
            run_id,
            iteration,
            agent,
            principal_id,
            provider,
            model,
            outcome,
            usage,
            reported_cost: None,
            occurred_at,
        })
    }

    pub fn with_reported_cost(mut self, cost: ReportedCost) -> Self {
        self.reported_cost = Some(cost);
        self
    }
}
