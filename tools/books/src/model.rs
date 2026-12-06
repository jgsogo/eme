//! Domain models for a user's book collection.

mod book;
mod book_input;
mod book_update;
mod reading_status;

pub use book::Book;
pub use book_input::BookInput;
pub use book_update::BookUpdate;
pub use reading_status::ReadingStatus;
