//! UsageDimensions domain type.

use super::*;

/// Named resource dimensions for one provider invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageDimensions {
    dimensions: BTreeMap<String, MeteredValue>,
}

impl Default for UsageDimensions {
    /// Standard dimensions start as unavailable, never as implicit zeroes.
    fn default() -> Self {
        Self {
            dimensions: BTreeMap::from([
                (Self::INPUT_TOKENS.into(), MeteredValue::Unavailable),
                (Self::OUTPUT_TOKENS.into(), MeteredValue::Unavailable),
                (Self::CACHED_INPUT_TOKENS.into(), MeteredValue::Unavailable),
                (Self::REASONING_TOKENS.into(), MeteredValue::Unavailable),
            ]),
        }
    }
}

impl UsageDimensions {
    pub const INPUT_TOKENS: &'static str = "input_tokens";
    pub const OUTPUT_TOKENS: &'static str = "output_tokens";
    pub const CACHED_INPUT_TOKENS: &'static str = "cached_input_tokens";
    pub const REASONING_TOKENS: &'static str = "reasoning_tokens";

    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, name: impl Into<String>, value: MeteredValue) -> Self {
        self.dimensions.insert(name.into(), value);
        self
    }

    pub fn get(&self, name: &str) -> MeteredValue {
        self.dimensions
            .get(name)
            .copied()
            .unwrap_or(MeteredValue::Unavailable)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, MeteredValue)> {
        self.dimensions
            .iter()
            .map(|(name, value)| (name.as_str(), *value))
    }

    pub fn is_empty(&self) -> bool {
        self.dimensions
            .values()
            .all(|value| *value == MeteredValue::Unavailable)
    }
}
