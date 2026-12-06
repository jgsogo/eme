//! Input data used to add a book to a user's collection.

use serde::{Deserialize, Serialize};

use super::ReadingStatus;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookInput {
    pub title: String,
    #[serde(default)]
    pub authors: Vec<String>,
    pub isbn: Option<String>,
    pub publisher: Option<String>,
    pub publication_year: Option<u16>,
    #[serde(default)]
    pub responsibility: Option<String>,
    #[serde(default)]
    pub publication_statement: Option<String>,
    #[serde(default)]
    pub physical_description: Option<String>,
    #[serde(default)]
    pub series: Option<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub subjects: Vec<String>,
    pub catalogue_url: Option<String>,
    pub rating: Option<u8>,
    #[serde(default = "default_status")]
    pub reading_status: ReadingStatus,
    #[serde(default)]
    pub want_to_buy: bool,
    pub review: Option<String>,
}

fn default_status() -> ReadingStatus {
    ReadingStatus::Pending
}
