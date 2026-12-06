//! SqliteExternalConnectionStore domain type.

use super::*;

#[derive(Clone)]
pub struct SqliteExternalConnectionStore {
    pub(super) db: Arc<Mutex<Connection>>,
    pub(super) cipher: CredentialCipher,
}
