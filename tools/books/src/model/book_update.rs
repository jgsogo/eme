//! Partial updates to a book in a user's collection.

use serde::{Deserialize, Deserializer, Serialize};

use super::ReadingStatus;

fn deserialize_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BookUpdate {
    pub title: Option<String>,
    pub authors: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub isbn: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub publisher: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub publication_year: Option<Option<u16>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub responsibility: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub publication_statement: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub physical_description: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub series: Option<Option<String>>,
    pub notes: Option<Vec<String>>,
    pub subjects: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub catalogue_url: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub rating: Option<Option<u8>>,
    pub reading_status: Option<ReadingStatus>,
    pub want_to_buy: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    pub review: Option<Option<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_distinguishes_missing_fields_from_explicit_null() {
        let missing: BookUpdate = serde_json::from_str(r#"{"title":"Updated"}"#).unwrap();
        assert_eq!(missing.isbn, None);

        let clear: BookUpdate = serde_json::from_str(r#"{"isbn":null,"review":null}"#).unwrap();
        assert_eq!(clear.isbn, Some(None));
        assert_eq!(clear.review, Some(None));

        let set: BookUpdate = serde_json::from_str(r#"{"isbn":"9788420412146"}"#).unwrap();
        assert_eq!(set.isbn, Some(Some("9788420412146".into())));
    }
}
