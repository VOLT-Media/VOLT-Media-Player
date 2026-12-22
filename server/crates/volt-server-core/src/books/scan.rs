use super::{
    Book, BookFormat, BookPart,
    archive::{Archive, is_picture},
    epub::{self, BookFacts},
};
use crate::app::music::{file_id, is_audio};
use crate::library::model::LibraryWalkProgress;
use anyhow::Result;
use lofty::{
    file::{AudioFile, TaggedFileExt},
    prelude::{Accessor, ItemKey},
    probe::Probe,
};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};
use volt_model::identity::ids::LibraryId;

/// What an address of the books library leads to.
#[derive(Debug, Clone)]
pub(crate) enum Asset {
    File(PathBuf),
    /// The picture inside an audio file.
    AudioCover(PathBuf),
    /// A picture inside an EPUB or comic.
    PageCover(PathBuf, String),
}

impl Asset {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::File(path) | Self::AudioCover(path) | Self::PageCover(path, _) => path,
        }
    }
}

/// The books of one folder. Addresses in them are asset names until a grant is issued.
#[derive(Debug, Default)]
pub(crate) struct Index {
    pub books: Vec<Book>,
    pub assets: HashMap<String, Asset>,
    /// Details of files that have not changed since are taken over by the next scan.
    details: HashMap<PathBuf, (Stamp, Details)>,
}

type Stamp = (u64, Option<SystemTime>);

#[derive(Debug, Clone, Default)]
struct Details {
    facts: BookFacts,
    album: Option<String>,
    disc: Option<u32>,
    track: Option<u32>,
    duration_ms: Option<i64>,
    cover: Option<String>,
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

fn format(path: &Path) -> Option<BookFormat> {
    match extension(path).as_str() {
        "epub" => Some(BookFormat::Epub),
        "pdf" => Some(BookFormat::Pdf),
        "cbz" => Some(BookFormat::Comic),
        "m4b" => Some(BookFormat::Audio),
        _ => is_audio(path).then_some(BookFormat::Audio),
    }
}

pub(crate) fn is_book(path: &Path) -> bool {
    format(path).is_some()
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NameChunk {
    Number(u64),
    Text(String),
}

/// Sorts "Part 2" before "Part 10".
pub(crate) fn natural_order(name: &str) -> Vec<NameChunk> {
    let mut chunks = Vec::new();
    let mut rest = name;
    while let Some(first) = rest.chars().next() {
        let digits = first.is_ascii_digit();
        let end = rest.find(|c: char| c.is_ascii_digit() != digits).unwrap_or(rest.len());
        let (chunk, after) = rest.split_at(end);
        chunks.push(match chunk.parse() {
            Ok(number) if digits => NameChunk::Number(number),
            _ => NameChunk::Text(chunk.to_lowercase()),
        });
        rest = after;
    }
    chunks
}

/// The number in "CD 2" or "Disc 03", for folders that only split up a longer book.
fn disc_number(name: &str) -> Option<u32> {
    let lower = name.trim().to_lowercase();
    let rest = ["cd", "disc", "disk"].iter().find_map(|word| lower.strip_prefix(word))?;
    rest.trim_matches([' ', '-', '_', '.', '#']).parse().ok()
}

/// "Dune (Disc 2)" and "Dune, CD 3" are both parts of "Dune".
fn without_disc(album: &str) -> &str {
    let trimmed = album.trim().trim_end_matches([')', ']']);
    let cut = trimmed.rfind(['(', '[', ',', '-', ':']);
    match cut {
        Some(at) if disc_number(&trimmed[at + 1..]).is_some() => trimmed[..at].trim(),
        _ => album.trim(),
    }
}

fn audio_details(path: &Path) -> Details {
    let media = Probe::open(path).ok().and_then(|probe| {
        probe.options(lofty::config::ParseOptions::new().read_cover_art(false)).read().ok()
    });
    let Some(media) = media else {
        return Details::default();
    };
    let duration = media.properties().duration().as_millis() as i64;
    let mut details = Details { duration_ms: (duration > 0).then_some(duration), ..Default::default() };
    if let Some(tag) = media.primary_tag().or_else(|| media.first_tag()) {
        let text = |key: ItemKey| {
            tag.get_string(&key).map(|value| value.trim().to_owned()).filter(|value| !value.is_empty())
        };
        details.album = text(ItemKey::AlbumTitle);
        details.disc = tag.disk().filter(|disc| *disc > 0);
        details.track = tag.track().filter(|track| *track > 0);
        details.facts = BookFacts {
            title: text(ItemKey::TrackTitle),
            author: text(ItemKey::AlbumArtist).or_else(|| text(ItemKey::TrackArtist)),
            // Audiobook makers store the reader as the composer.
            narrator: text(ItemKey::Composer),
            series: text(ItemKey::Movement),
            series_position: text(ItemKey::MovementNumber),
            description: text(ItemKey::PodcastDescription)
                .or_else(|| text(ItemKey::Description))
                .or_else(|| text(ItemKey::Comment)),
            year: tag.year().filter(|year| *year > 0).and_then(|year| year.try_into().ok()),
        };
    }
    details
}

fn details(path: &Path) -> Details {
    match format(path) {
        Some(BookFormat::Audio) => audio_details(path),
        Some(BookFormat::Epub) => Archive::open(path)
            .and_then(|mut archive| epub::package(&mut archive))
            .map(|package| Details { facts: package.facts, cover: package.cover, ..Default::default() })
            .unwrap_or_default(),
        Some(BookFormat::Comic) => Details {
            cover: Archive::open(path).ok().and_then(|archive| comic_pages(&archive).into_iter().next()),
            ..Default::default()
        },
        _ => Details::default(),
    }
}

/// The pictures of a comic in reading order.
pub(crate) fn comic_pages(archive: &Archive) -> Vec<String> {
    let mut pages: Vec<String> = archive
        .names()
        .filter(|name| is_picture(name) && !name.starts_with("__MACOSX/"))
        .filter(|name| !name.rsplit('/').next().unwrap_or_default().starts_with('.'))
        .map(Cow::into_owned)
        .collect();
    pages.sort_by_cached_key(|name| natural_order(name));
    pages
}

struct Folder {
    path: PathBuf,
    /// Every file in it by lower-case name, to find covers and descriptions.
    files: HashMap<String, PathBuf>,
}

impl Folder {
    fn picture(&self, stem: &str) -> Option<PathBuf> {
        let stem = stem.to_lowercase();
        ["jpg", "jpeg", "png", "webp"].iter().find_map(|ext| self.files.get(&format!("{stem}.{ext}")).cloned())
    }
}

/// A book or audiobook while its files are being gathered.
struct Draft<'a> {
    format: BookFormat,
    key: String,
    folder: &'a Folder,
    /// Whether pictures and descriptions named after the folder can only mean this book.
    alone: bool,
    files: Vec<PathBuf>,
    /// The name to show when the files don't say.
    fallback_title: String,
}

pub(crate) fn scan(
    library: LibraryId,
    root: &Path,
    previous: Option<&Index>,
    progress: &mut LibraryWalkProgress,
    observe: &mut impl FnMut(&LibraryWalkProgress) -> Result<()>,
) -> Result<Index> {
    let mut index = Index::default();
    let (folders, found) = walk(root, progress, observe)?;
    for (read, path) in found.iter().enumerate() {
        if read % 16 == 0 {
            observe(progress)?;
        }
        let stamp = fs::metadata(path).map(|m| (m.len(), m.modified().ok())).unwrap_or_default();
        let known = previous
            .and_then(|index| index.details.get(path))
            .filter(|(before, _)| *before == stamp)
            .map(|(_, details)| details.clone());
        index.details.insert(path.clone(), (stamp, known.unwrap_or_else(|| details(path))));
    }
    let drafts = audiobooks(root, &folders, &found, &index).into_iter().chain(documents(&folders, &found));
    for draft in drafts {
        let book = finish(library, root, draft, &mut index);
        index.books.push(book);
    }
    observe(progress)?;
    Ok(index)
}

fn walk(
    root: &Path,
    progress: &mut LibraryWalkProgress,
    observe: &mut impl FnMut(&LibraryWalkProgress) -> Result<()>,
) -> Result<(BTreeMap<PathBuf, Folder>, Vec<PathBuf>)> {
    let mut folders = BTreeMap::new();
    let mut found = Vec::new();
    let mut waiting = vec![root.to_owned()];
    while let Some(dir) = waiting.pop() {
        observe(progress)?;
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if dir == root => return Err(error.into()),
            Err(_) => {
                progress.unreadable_directories += 1;
                continue;
            }
        };
        progress.directories_visited += 1;
        let mut files = HashMap::new();
        let mut incomplete = false;
        for entry in entries {
            let Ok((entry, kind)) = entry.and_then(|entry| entry.file_type().map(|kind| (entry, kind))) else {
                incomplete = true;
                continue;
            };
            let path = entry.path();
            let file_name = name(&path);
            if file_name.starts_with('.') {
                continue;
            }
            if kind.is_dir() {
                waiting.push(path);
                continue;
            }
            progress.files_examined += 1;
            if !kind.is_file() {
                progress.items_ignored += 1;
                continue;
            }
            if is_book(&path) {
                progress.candidates_accepted += 1;
                found.push(path.clone());
            } else {
                progress.items_ignored += 1;
            }
            files.insert(file_name.to_lowercase(), path);
        }
        progress.unreadable_directories += u64::from(incomplete);
        folders.insert(dir.clone(), Folder { path: dir, files });
    }
    found.sort();
    Ok((folders, found))
}

/// The recordings in one folder are one audiobook, unless their tags name several.
fn audiobooks<'a>(
    root: &Path,
    folders: &'a BTreeMap<PathBuf, Folder>,
    found: &[PathBuf],
    index: &Index,
) -> Vec<Draft<'a>> {
    let mut by_folder: BTreeMap<&Path, Vec<&PathBuf>> = BTreeMap::new();
    for file in found.iter().filter(|file| format(file) == Some(BookFormat::Audio)) {
        let mut folder = file.parent().unwrap_or(root);
        if folder != root && disc_number(&name(folder)).is_some() {
            folder = folder.parent().unwrap_or(root);
        }
        by_folder.entry(folder).or_default().push(file);
    }
    let mut drafts = Vec::new();
    for (path, files) in by_folder {
        let album = |file: &PathBuf| {
            index.details[file].1.album.as_deref().map(without_disc).map(str::to_owned).unwrap_or_default()
        };
        let mut names: HashSet<String> = files.iter().map(|file| album(file).to_lowercase()).collect();
        names.remove("");
        let only = (names.len() == 1 && path != root).then(|| names.into_iter().next().unwrap_or_default());
        let mut groups: BTreeMap<String, (String, Vec<PathBuf>)> = BTreeMap::new();
        for file in files {
            let title = album(file);
            let (key, title) = match (&only, title.is_empty()) {
                (Some(only), true) => (only.clone(), title),
                // Loose files without a name for the whole are separate books.
                (_, true) if path == root => (stem(file).to_lowercase(), stem(file)),
                _ => (title.to_lowercase(), title),
            };
            let group = groups.entry(key).or_default();
            if group.0.is_empty() {
                group.0 = title;
            }
            group.1.push(file.clone());
        }
        let alone = groups.len() == 1 && path != root;
        for (key, (title, mut files)) in groups {
            put_in_order(&mut files, index);
            let fallback_title = if title.is_empty() { name(path) } else { title };
            drafts.push(Draft { format: BookFormat::Audio, key, folder: &folders[path], alone, files, fallback_title });
        }
    }
    drafts
}

/// Track numbers decide when they are complete; otherwise the file names do.
fn put_in_order(files: &mut [PathBuf], index: &Index) {
    let position = |file: &PathBuf| {
        let details = &index.details[file].1;
        let folder = file.parent().and_then(|folder| disc_number(&name(folder)));
        Some((folder.or(details.disc).unwrap_or(1), details.track?))
    };
    let positions: HashSet<_> = files.iter().filter_map(&position).collect();
    if positions.len() == files.len() {
        files.sort_by_key(|file| position(file));
    } else {
        files.sort_by_cached_key(|file| natural_order(&file.to_string_lossy()));
    }
}

/// The same book saved as both EPUB and PDF is listed once, in the format that reads best.
fn documents<'a>(folders: &'a BTreeMap<PathBuf, Folder>, found: &[PathBuf]) -> Vec<Draft<'a>> {
    let mut chosen: BTreeMap<(&Path, String), (u8, BookFormat, &PathBuf)> = BTreeMap::new();
    for file in found {
        let (rank, format) = match format(file) {
            Some(BookFormat::Epub) => (0, BookFormat::Epub),
            Some(BookFormat::Pdf) => (1, BookFormat::Pdf),
            Some(BookFormat::Comic) => (2, BookFormat::Comic),
            _ => continue,
        };
        let Some(folder) = file.parent() else { continue };
        let entry = chosen.entry((folder, stem(file).to_lowercase())).or_insert((rank, format, file));
        if rank < entry.0 {
            *entry = (rank, format, file);
        }
    }
    let mut in_folder: HashMap<&Path, usize> = HashMap::new();
    for (folder, _) in chosen.keys() {
        *in_folder.entry(folder).or_default() += 1;
    }
    chosen
        .into_iter()
        .map(|((folder, key), (_, format, file))| Draft {
            format,
            key: format!("file:{key}"),
            folder: &folders[folder],
            alone: in_folder[folder] == 1,
            files: vec![file.clone()],
            fallback_title: stem(file),
        })
        .collect()
}

fn finish(library: LibraryId, root: &Path, draft: Draft<'_>, index: &mut Index) -> Book {
    let first = draft.files[0].clone();
    let first_stem = stem(&first);
    let folders: Vec<String> = draft
        .folder
        .path
        .strip_prefix(root)
        .unwrap_or(Path::new(""))
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let id = digest(&format!("{library}\0{}\0{}", folders.join("/"), draft.key));

    let own = &index.details[&first].1;
    let mut inside = own.facts.clone();
    let inside_cover = own.cover.clone();
    if draft.format == BookFormat::Audio {
        // The title of a recording is a chapter; the album is the book.
        inside.title = Some(draft.fallback_title.clone());
    }
    let beside = draft
        .folder
        .files
        .get(&format!("{}.opf", first_stem.to_lowercase()))
        .or_else(|| draft.alone.then(|| draft.folder.files.get("metadata.opf")).flatten())
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|xml| epub::facts(&xml).ok())
        .unwrap_or_default();
    let author_folder = match draft.format {
        // Author / Title / recordings
        BookFormat::Audio => (folders.len() > 1).then(|| folders[0].clone()),
        _ => folders.first().cloned(),
    };

    let picture = draft
        .folder
        .picture(&first_stem)
        .or_else(|| draft.alone.then(|| ["cover", "folder", "front"].iter().find_map(|n| draft.folder.picture(n))).flatten())
        .map(Asset::File)
        .or(match (draft.format, inside_cover) {
            (BookFormat::Audio, _) => Some(Asset::AudioCover(first.clone())),
            (_, Some(cover)) => Some(Asset::PageCover(first.clone(), cover)),
            _ => None,
        });
    let cover_url = picture.map(|asset| {
        let cover = format!("cover-{}", file_id(asset.path()));
        index.assets.insert(cover.clone(), asset);
        cover
    });

    let titles: HashSet<_> = draft.files.iter().map(|file| index.details[file].1.facts.title.clone()).collect();
    let titled = titles.len() == draft.files.len() && !titles.contains(&None);
    let parts = draft
        .files
        .iter()
        .map(|file| {
            let details = &index.details[file].1;
            let part = file_id(file);
            index.assets.insert(part.clone(), Asset::File(file.clone()));
            BookPart {
                id: part.clone(),
                title: details.facts.title.clone().filter(|_| titled).unwrap_or_else(|| stem(file)),
                duration_ms: details.duration_ms,
                url: part,
            }
        })
        .collect();
    let series = beside.series.or(inside.series);
    Book {
        id,
        format: draft.format,
        title: beside.title.or(inside.title).unwrap_or(draft.fallback_title),
        author: beside.author.or(inside.author).or(author_folder).unwrap_or_default(),
        narrator: beside.narrator.or(inside.narrator),
        series_position: beside.series_position.or(inside.series_position).filter(|_| series.is_some()),
        series,
        description: beside.description.or(inside.description),
        year: beside.year.or(inside.year),
        cover_url,
        parts,
    }
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn books(files: &[&str]) -> Result<Vec<Book>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, b"fixture")?;
        }
        let mut index =
            scan(LibraryId::new(), &root, None, &mut LibraryWalkProgress::default(), &mut |_| Ok(()))?;
        index.books.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(index.books)
    }

    #[test]
    fn a_folder_of_recordings_is_one_audiobook_in_natural_order() -> Result<()> {
        let books = books(&[
            "Mara Ellison/Harbour/CD 2/Part 1.mp3",
            "Mara Ellison/Harbour/CD 1/Part 10.mp3",
            "Mara Ellison/Harbour/CD 1/Part 2.mp3",
            "Loose one.m4b",
            "Loose two.m4b",
        ])?;
        let titles: Vec<_> = books.iter().map(|b| (b.title.as_str(), b.author.as_str(), b.parts.len())).collect();
        assert_eq!(titles, [("Harbour", "Mara Ellison", 3), ("Loose one", "", 1), ("Loose two", "", 1)]);
        let parts: Vec<_> = books[0].parts.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(parts, ["Part 2", "Part 10", "Part 1"]);
        Ok(())
    }

    #[test]
    fn one_book_in_two_formats_is_listed_once() -> Result<()> {
        let books = books(&["Author/Tides.pdf", "Author/Tides.epub", "Author/Tides.jpg", "Author/Other.pdf"])?;
        let listed: Vec<_> =
            books.iter().map(|b| (b.title.as_str(), b.format, b.cover_url.is_some())).collect();
        assert_eq!(listed, [("Other", BookFormat::Pdf, false), ("Tides", BookFormat::Epub, true)]);
        assert_eq!(books[0].author, "Author");
        Ok(())
    }

    #[test]
    fn disc_names_are_not_part_of_the_title() {
        assert_eq!(without_disc("Dune (Disc 2)"), "Dune");
        assert_eq!(without_disc("Dune, CD 3"), "Dune");
        assert_eq!(without_disc("Catch-22"), "Catch-22");
        assert_eq!(without_disc("Dune (Unabridged)"), "Dune (Unabridged)");
        assert_eq!(disc_number("CDs"), None);
    }
}
