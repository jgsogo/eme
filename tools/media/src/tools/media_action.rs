//! MediaAction type.

use super::*;

#[derive(Clone, Copy)]
pub(super) enum MediaAction {
    Profiles,
    Recommend,
    Search,
    Details,
    Availability,
    History,
    Watchlist,
    Rate,
    Preferences,
    SyncHistory,
}
