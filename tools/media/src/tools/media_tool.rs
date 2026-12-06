//! MediaTool type.

use super::*;

/// Dependencies shared by the registered media tools.
#[derive(Clone)]
pub pub(super) struct MediaToolServices {
    store: MediaStore,
    config: MediaConfig,
    tmdb: Option<TmdbClient>,
    watchmode: Option<WatchmodeClient>,
    recommendations: Option<crate::RecommendationService>,
    sync: Option<TraktSyncService>,
}
