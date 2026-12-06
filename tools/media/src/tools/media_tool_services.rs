//! MediaToolServices type.

use super::*;

/// Dependencies shared by the registered media tools.
#[derive(Clone)]
pub struct MediaToolServices {
    pub(super) store: MediaStore,
    pub(super) config: MediaConfig,
    pub(super) tmdb: Option<TmdbClient>,
    pub(super) watchmode: Option<WatchmodeClient>,
    pub(super) recommendations: Option<crate::RecommendationService>,
    pub(super) sync: Option<TraktSyncService>,
}
