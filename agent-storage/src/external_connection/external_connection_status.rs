//! Lifecycle state of an external provider connection.
use serde::{Deserialize, Serialize};

impl CredentialCipher {
    pub fn new(key: [u8; 32]) -> Self {
        Self { key }
    }
    fn cipher(&self) -> Result<LessSafeKey, ExternalConnectionStorageError> {
        UnboundKey::new(&AES_256_GCM, &self.key)
            .map(LessSafeKey::new)
            .map_err(|_| ExternalConnectionStorageError::Encryption)
    }
    /// Encrypts using AES-256-GCM; output is nonce || ciphertext || tag.
    pub fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>, ExternalConnectionStorageError> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| ExternalConnectionStorageError::Encryption)?;
        let mut data = plain.to_vec();
        self.cipher()?
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data)
            .map_err(|_| ExternalConnectionStorageError::Encryption)?;
        let mut out = nonce.to_vec();
        out.extend(data);
        Ok(out)
    }
    pub fn decrypt(&self, data: &[u8]) -> Result<Vec<u8>, ExternalConnectionStorageError> {
        if data.len() < NONCE_LEN + 16 {
            return Err(ExternalConnectionStorageError::Encryption);
        }
        let nonce: [u8; NONCE_LEN] = data[..NONCE_LEN]
            .try_into()
            .map_err(|_| ExternalConnectionStorageError::Encryption)?;
        let mut ciphertext = data[NONCE_LEN..].to_vec();
        self.cipher()?
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::empty(),
                &mut ciphertext,
            )
            .map(|v| v.to_vec())
            .map_err(|_| ExternalConnectionStorageError::Encryption)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalConnectionStatus {
    Active,
    Broken,
    Revoked,
}
