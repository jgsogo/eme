//! Input required to create an external provider connection.

use crate::UserId;

pub struct NewExternalConnection {
    pub owner_id: UserId,
    pub provider: String,
    pub provider_subject: String,
    pub display_email: Option<String>,
    pub refresh_token: String,
    pub granted_scopes: Vec<String>,
}
