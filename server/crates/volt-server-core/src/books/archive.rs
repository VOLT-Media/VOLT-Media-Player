use anyhow::{Context, Result, ensure};
use std::{
    borrow::Cow,
    fs::File,
    io::{BufReader, Read},
    path::Path,
};
use zip::ZipArchive;

/// Far beyond a real page or picture. Keeps a crafted file from filling the memory.
const LARGEST_ENTRY: u64 = 64 * 1024 * 1024;

/// An EPUB or comic: a zip file with pages and pictures inside.
pub(crate) struct Archive(ZipArchive<BufReader<File>>);

impl Archive {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        Ok(Self(ZipArchive::new(BufReader::new(file))?))
    }

    /// Leaves out names that can't be read as text.
    pub(crate) fn names(&self) -> impl Iterator<Item = Cow<'_, str>> {
        self.0.file_names().filter_map(Result::ok)
    }

    pub(crate) fn size(&mut self, name: &str) -> Option<u64> {
        self.0.by_name(name).ok().map(|entry| entry.size())
    }

    pub(crate) fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        let entry = self.0.by_name(name).with_context(|| format!("no {name} in the book"))?;
        ensure!(entry.is_file(), "{name} is not a file");
        let mut bytes = Vec::new();
        entry.take(LARGEST_ENTRY + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LARGEST_ENTRY, "{name} is too large");
        Ok(bytes)
    }

    pub(crate) fn read_text(&mut self, name: &str) -> Result<String> {
        let bytes = self.read(name)?;
        let (text, _, _) = encoding_rs::UTF_8.decode(&bytes);
        Ok(text.into_owned())
    }
}

pub(crate) fn is_picture(name: &str) -> bool {
    picture_type(name).is_some()
}

fn picture_type(name: &str) -> Option<&'static str> {
    Some(match extension(name).as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        _ => return None,
    })
}

fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default()
}

/// The type an entry is served as, or `None` for anything a page has no use for.
pub(crate) fn content_type(name: &str, bytes: &[u8]) -> Option<&'static str> {
    if let Some(picture) = picture_type(name) {
        return Some(picture);
    }
    Some(match extension(name).as_str() {
        // Strict parsing shows an error page for the many books with sloppy markup.
        "xhtml" | "html" | "htm" | "xml" => {
            let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
            let strict = std::str::from_utf8(bytes)
                .is_ok_and(|text| roxmltree::Document::parse_with_options(text, options).is_ok());
            if strict { "application/xhtml+xml" } else { "text/html; charset=utf-8" }
        }
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "mp4" => "video/mp4",
        _ => return None,
    })
}
