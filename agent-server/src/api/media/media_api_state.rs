//! MediaApiState API type.

use super::*;

/// Runtime state shared by media integration routes.
#[derive(Clone, Default)]
pub struct MediaApiState {
    pub media: Option<MediaStore>,
    pub families: Option<Arc<dyn FamilyStore>>,
    pub trakt_oauth: Option<Arc<TraktOAuthService>>,
    pub trakt_sync: Option<TraktSyncService>,
}
