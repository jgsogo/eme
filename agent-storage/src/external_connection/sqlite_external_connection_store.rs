//! SQLite implementation of the external-connection persistence contract.

use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::Connection;
use std::{path::Path, sync::Arc};
use tokio::sync::Mutex;

use super::CredentialCipher;

#[derive(Clone)]
pub struct SqliteExternalConnectionStore {
    pub(super) db: Arc<Mutex<Connection>>,
    pub(super) cipher: CredentialCipher,
}
