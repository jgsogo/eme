//! SqliteConnectedCalendarStore domain type.

use super::*;

#[derive(Clone)]
pub struct SqliteConnectedCalendarStore {
    pub(super) db: std::sync::Arc<std::sync::Mutex<Connection>>,
}
