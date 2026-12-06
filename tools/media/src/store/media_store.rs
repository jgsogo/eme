//! MediaStore type.

use super::*;

/// SQLite-backed persistence for media data.
///
/// Family membership remains owned by `agent-storage`; this store only scopes
/// media records by the authoritative family ID supplied by the application.
#[derive(Clone)]
pub struct MediaStore {
    pub(super) connection: Arc<Mutex<Connection>>,
}
