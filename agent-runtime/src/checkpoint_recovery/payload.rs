//! Deserialization payload used when validating a runtime checkpoint.

use super::*;

#[derive(Deserialize)]
pub(super) struct Payload {
    pub(super) messages: Vec<crate::Message>,
    pub(super) iteration: usize,
}
