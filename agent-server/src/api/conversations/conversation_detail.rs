//! ConversationDetail API type.

use super::*;

#[derive(serde::Serialize)]
pub(super) struct ConversationDetail {
    #[serde(flatten)]
    pub(super) conversation: Conversation,
    pub(super) history_tokens_estimate: usize,
}
