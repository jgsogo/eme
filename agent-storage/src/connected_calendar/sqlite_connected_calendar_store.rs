//! SQLite implementation of the connected-calendar persistence contract.
use rusqlite::Connection;
use std::sync::{Arc, Mutex};
#[derive(Clone)]
pub struct SqliteConnectedCalendarStore {
    pub(super) db: Arc<Mutex<Connection>>,
}
