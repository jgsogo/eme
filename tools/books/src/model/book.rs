//! A book stored in a user's collection.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::ReadingStatus;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Book {
    pub id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub isbn: Option<String>,
    pub publisher: Option<String>,
    pub publication_year: Option<u16>,
    pub responsibility: Option<String>,
    pub publication_statement: Option<String>,
    pub physical_description: Option<String>,
    pub series: Option<String>,
    pub notes: Vec<String>,
    pub subjects: Vec<String>,
    pub catalogue_url: Option<String>,
    pub rating: Option<u8>,
    pub reading_status: ReadingStatus,
    pub want_to_buy: bool,
    pub review: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
