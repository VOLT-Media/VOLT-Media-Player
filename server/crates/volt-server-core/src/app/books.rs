use super::{ActorContext, App, LibraryId};
use crate::books::{
    Book, BookChapter, BookFormat, BookProgress, BookSection, COLLECTION_TYPE, OpenedBook, ShelvedBook,
    archive::{self, Archive},
    epub,
    scan::{Asset, Index, comic_pages},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use lofty::{file::TaggedFileExt, picture::PictureType, probe::Probe};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use url::Url;
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::UserId;

const LONGEST_LOCATOR: usize = 512;
const SPEEDS: std::ops::RangeInclusive<f64> = 0.5..=3.0;
/// Opening a book reads chapters from at most this many recordings. A book split into
/// more files than this has one for each chapter.
const MOST_RECORDINGS_WITH_CHAPTERS: usize = 12;

/// A file of a book, or the bytes of something inside one.
pub enum BookAsset {
    File(PathBuf),
    Bytes(&'static str, Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SaveBookProgress {
    pub book_id: String,
    pub locator: String,
    pub fraction: f64,
    pub finished: bool,
    pub speed: Option<f64>,
}

struct BookFolder {
    library: LibraryId,
    library_name: String,
    directory: PathBuf,
    index: Arc<Index>,
}

impl App {
    /// Every book this account may open, by title.
    pub fn books(&self, actor: &ActorContext) -> Result<Vec<ShelvedBook>> {
        let progress = self.book_progress.all(reader(actor)?)?;
        let mut books = Vec::new();
        for folder in self.book_folders(actor)? {
            let ticket = self.book_ticket(actor, &folder)?;
            books.extend(folder.index.books.iter().map(|book| shelved(&folder, book, ticket, &progress)));
        }
        books.sort_by_cached_key(|item| (item.book.title.to_lowercase(), item.book.id.clone()));
        books.dedup_by(|a, b| a.book.id == b.book.id);
        Ok(books)
    }

    /// One book with everything a player or reader needs.
    pub fn open_book(&self, actor: &ActorContext, id: &str) -> Result<OpenedBook> {
        let progress = self.book_progress.all(reader(actor)?)?;
        let (folder, book) = self.find_book(actor, id)?;
        let ticket = self.book_ticket(actor, &folder)?;
        let mut opened = OpenedBook {
            shelved: shelved(&folder, &book, ticket, &progress),
            chapters: Vec::new(),
            sections: Vec::new(),
            contents: Vec::new(),
        };
        let file = &book.parts[0];
        match book.format {
            BookFormat::Audio => opened.chapters = self.book_chapters(&folder.index, &book),
            BookFormat::Pdf => {}
            BookFormat::Epub | BookFormat::Comic => {
                let mut archive = Archive::open(folder.index.assets[&file.id].path())?;
                let names = if book.format == BookFormat::Epub {
                    let package = epub::package(&mut archive)?;
                    opened.contents = epub::contents(&mut archive, &package);
                    package.spine
                } else {
                    comic_pages(&archive)
                };
                ensure!(!names.is_empty(), "This book has no pages");
                opened.sections = names
                    .into_iter()
                    .map(|name| BookSection {
                        weight: archive.size(&name).unwrap_or_default(),
                        url: inside_url(ticket, &file.id, &name),
                    })
                    .collect();
            }
        }
        Ok(opened)
    }

    pub fn save_book_progress(&self, actor: &ActorContext, input: SaveBookProgress) -> Result<BookProgress> {
        let user = reader(actor)?;
        ensure!((0.0..=1.0).contains(&input.fraction), "The progress must be between 0 and 1");
        ensure!(input.speed.is_none_or(|speed| SPEEDS.contains(&speed)), "This speed is not supported");
        ensure!(input.locator.len() <= LONGEST_LOCATOR, "The place in the book is too long");
        let (folder, book) = self.find_book(actor, &input.book_id)?;
        let progress = BookProgress {
            locator: input.locator,
            fraction: input.fraction,
            finished: input.finished,
            speed: input.speed,
            updated_at_ms: TimestampMs::now().0 as i64,
        };
        self.book_progress.save(user, folder.library, &book.id, &progress)?;
        Ok(progress)
    }

    pub fn forget_book_progress(&self, actor: &ActorContext, id: &str) -> Result<()> {
        self.book_progress.forget(reader(actor)?, id)
    }

    /// What a scan found in one library, for the people who manage it.
    pub fn library_book_inventory(&self, actor: &ActorContext, root_id: LibraryId) -> Result<Vec<Book>> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        if !self
            .library_roots(actor)?
            .iter()
            .any(|root| root.id == root_id && root.collection_type.as_deref() == Some(COLLECTION_TYPE))
        {
            bail!("Books library unavailable");
        }
        let mut books = Vec::new();
        for path in self.library_root_paths(actor, root_id)? {
            books.extend(self.library.books.index(root_id, &fs::canonicalize(path)?)?.books.iter().cloned());
        }
        books.sort_by_cached_key(|book| (book.title.to_lowercase(), book.id.clone()));
        books.dedup_by(|a, b| a.id == b.id);
        Ok(books)
    }

    pub fn book_asset(&self, ticket: Uuid, asset: &str, remote: bool) -> Result<BookAsset> {
        match self.granted_book_asset(ticket, asset, remote)? {
            Asset::File(path) => Ok(BookAsset::File(path)),
            Asset::AudioCover(path) => {
                let media = Probe::open(&path)?.read()?;
                let pictures = || media.tags().iter().flat_map(|tag| tag.pictures());
                let picture = pictures()
                    .find(|picture| picture.pic_type() == PictureType::CoverFront)
                    .or_else(|| pictures().next())
                    .context("This recording has no picture")?;
                let kind = match picture.data() {
                    [0x89, b'P', b'N', b'G', ..] => "image/png",
                    [b'G', b'I', b'F', ..] => "image/gif",
                    _ => "image/jpeg",
                };
                Ok(BookAsset::Bytes(kind, picture.data().to_vec()))
            }
            Asset::PageCover(path, name) => inside(&path, &name),
        }
    }

    /// A page, picture, style or font inside an EPUB or comic.
    pub fn book_page(&self, ticket: Uuid, asset: &str, name: &str, remote: bool) -> Result<BookAsset> {
        match self.granted_book_asset(ticket, asset, remote)? {
            Asset::File(path) => inside(&path, name),
            _ => bail!("Unknown book"),
        }
    }

    fn granted_book_asset(&self, ticket: Uuid, asset: &str, remote: bool) -> Result<Asset> {
        let grant = self.library.books.grants.get(ticket)?;
        self.ensure_media_grant(&grant, COLLECTION_TYPE, remote)?;
        let asset = grant.index.assets.get(asset).context("Unknown book file")?.clone();
        let resolved = fs::canonicalize(asset.path())?;
        if resolved != asset.path() || !resolved.starts_with(&grant.directory) {
            bail!("Book file moved");
        }
        Ok(asset)
    }

    fn book_folders(&self, actor: &ActorContext) -> Result<Vec<BookFolder>> {
        self.playable_folders(actor, COLLECTION_TYPE)?
            .into_iter()
            .map(|(root, directory)| {
                Ok(BookFolder {
                    library: root.id,
                    library_name: root.name,
                    index: self.library.books.index(root.id, &directory)?,
                    directory,
                })
            })
            .collect()
    }

    fn find_book(&self, actor: &ActorContext, id: &str) -> Result<(BookFolder, Book)> {
        self.book_folders(actor)?
            .into_iter()
            .find_map(|folder| {
                let book = folder.index.books.iter().find(|book| book.id == id)?.clone();
                Some((folder, book))
            })
            .ok_or_else(|| anyhow!("This book is no longer in the library"))
    }

    fn book_ticket(&self, actor: &ActorContext, folder: &BookFolder) -> Result<Uuid> {
        let session = actor.session_id().ok_or_else(|| anyhow!("Sign in to open books"))?;
        self.library.books.grants.issue(
            session,
            folder.library,
            folder.directory.clone(),
            folder.index.clone(),
        )
    }

    /// The chapters inside the recordings, or one for each recording that has none.
    fn book_chapters(&self, index: &Index, book: &Book) -> Vec<BookChapter> {
        if let Some(known) = self.library.books.chapters.lock().get(&book.id) {
            return known.to_vec();
        }
        let read = book.parts.len() <= MOST_RECORDINGS_WITH_CHAPTERS;
        let probe = self.media_runtime.probe_backend();
        let mut chapters = Vec::new();
        for (part, recording) in book.parts.iter().enumerate() {
            let path = index.assets[&recording.id].path();
            let marks = read
                .then(|| probe.probe(&path.to_string_lossy()).ok())
                .flatten()
                .map(|details| details.chapters)
                .unwrap_or_default();
            if marks.len() < 2 {
                chapters.push(BookChapter { title: recording.title.clone(), part, start_ms: 0 });
                continue;
            }
            chapters.extend(marks.into_iter().enumerate().map(|(number, mark)| BookChapter {
                title: mark
                    .title
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| format!("Chapter {}", number + 1)),
                part,
                start_ms: mark.start_position_ms as i64,
            }));
        }
        self.library.books.chapters.lock().insert(book.id.clone(), Arc::new(chapters.clone()));
        chapters
    }
}

fn reader(actor: &ActorContext) -> Result<UserId> {
    actor.user_id().ok_or_else(|| anyhow!("Sign in to open books"))
}

fn shelved(
    folder: &BookFolder,
    book: &Book,
    ticket: Uuid,
    progress: &HashMap<String, BookProgress>,
) -> ShelvedBook {
    let url = |id: &str| format!("/media/books/{ticket}/{id}");
    let mut book = book.clone();
    book.cover_url = book.cover_url.map(|id| url(&id));
    for part in &mut book.parts {
        part.url = url(&part.id);
    }
    ShelvedBook {
        progress: progress.get(&book.id).cloned(),
        library_name: folder.library_name.clone(),
        book,
    }
}

fn inside_url(ticket: Uuid, asset: &str, name: &str) -> String {
    let mut url = Url::parse("http://volt/").expect("a fixed address");
    url.path_segments_mut()
        .expect("an http address has a path")
        .extend(["media", "books", &ticket.to_string(), asset, "inside"])
        .extend(name.split('/'));
    url.path().to_owned()
}

fn inside(path: &Path, name: &str) -> Result<BookAsset> {
    let bytes = Archive::open(path)?.read(name)?;
    let kind = archive::content_type(name, &bytes).context("This file is not part of a page")?;
    Ok(BookAsset::Bytes(kind, bytes))
}
