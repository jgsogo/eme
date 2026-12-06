//! CredentialCipher domain type.

use super::*;

#[derive(Clone)]
pub struct CredentialCipher {
    pub(super) key: [u8; 32],
}
