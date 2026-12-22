//! Books and audiobooks. A library of type `books` holds both; each is found by
//! scanning its folders, and only a person's place in it is stored.

pub(crate) mod archive;
pub(crate) mod catalog;
pub(crate) mod epub;
pub(crate) mod scan;
pub(crate) mod store;

pub const COLLECTION_TYPE: &str = "books";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookFormat {
    Audio,
    Epub,
    Pdf,
    Comic,
}

/// One recording of an audiobook, or the single file of a book.
#[derive(Debug, Clone, PartialEq)]
pub struct BookPart {
    pub id: String,
    pub title: String,
    pub duration_ms: Option<i64>,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub id: String,
    pub format: BookFormat,
    pub title: String,
    pub author: String,
    pub narrator: Option<String>,
    pub series: Option<String>,
    pub series_position: Option<String>,
    pub description: Option<String>,
    pub year: Option<i32>,
    pub cover_url: Option<String>,
    pub parts: Vec<BookPart>,
}

/// A chapter starts inside one part, so it stays right when a length is only an estimate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookChapter {
    pub title: String,
    pub part: usize,
    pub start_ms: i64,
}

/// One page file of an EPUB, or one picture of a comic.
#[derive(Debug, Clone, PartialEq)]
pub struct BookSection {
    pub url: String,
    /// Its size, to tell how far into the book it is.
    pub weight: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookContentsEntry {
    pub title: String,
    pub section: usize,
    pub fragment: Option<String>,
    pub depth: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BookProgress {
    /// Where the person is, in the words of the player or reader that wrote it.
    pub locator: String,
    /// How much of the whole is behind them, from 0 to 1.
    pub fraction: f64,
    pub finished: bool,
    pub speed: Option<f64>,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone)]
pub struct ShelvedBook {
    pub book: Book,
    pub library_name: String,
    pub progress: Option<BookProgress>,
}

#[derive(Debug, Clone)]
pub struct OpenedBook {
    pub shelved: ShelvedBook,
    pub chapters: Vec<BookChapter>,
    pub sections: Vec<BookSection>,
    pub contents: Vec<BookContentsEntry>,
}
