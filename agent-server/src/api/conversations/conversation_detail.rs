//! ConversationDetail API type.

use super::*;

#[derive(serde::Serialize)]
struct ConversationDetail {
    #[serde(flatten)]
    pub(super) conversation: Conversation,
    pub(super) history_tokens_estimate: usize,
}
