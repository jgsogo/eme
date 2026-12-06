//! Encryption helper for persisted provider credentials.

#[derive(Clone)]
pub struct CredentialCipher {
    pub(super) key: [u8; 32],
}
