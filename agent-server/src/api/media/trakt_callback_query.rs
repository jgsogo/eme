//! TraktCallbackQuery API type.

use super::*;

#[derive(Debug, Deserialize)]
pub struct TraktCallbackQuery {
    pub state: String,
    pub code: Option<String>,
    pub error: Option<String>,
}
