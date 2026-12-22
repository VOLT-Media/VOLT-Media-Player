use super::media_grants::MediaGrants;
use super::{ActorContext, App, LibraryId};
use crate::library::model::{LibraryScanReport, LibraryWalkProgress, LibraryWalkSummary};
use crate::library::service::{LibraryScanExecutionReport, LibraryScanObserver};
use anyhow::{Result, anyhow, bail};
use lofty::{
    file::{AudioFile, TaggedFileExt},
    picture::PictureType,
    prelude::{Accessor, ItemKey},
    probe::Probe,
};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<i64>,
    pub bitrate_kbps: Option<u32>,
    pub format: String,
    pub lyrics: Option<String>,
    pub stream_url: String,
    pub disc: u32,
    /// Position on the disc; 0 when the file does not say.
    pub number: u32,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub channels: Option<u8>,
    pub sample_rate: Option<u32>,
}
#[derive(Debug, Clone)]
pub struct Album {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artwork_url: Option<String>,
    pub tracks: Vec<Track>,
}
/// What a music address leads to.
#[derive(Debug, Clone)]
pub enum MusicAsset {
    File(PathBuf),
    /// A cover that is stored inside a song.
    Picture { mime: &'static str, data: Vec<u8> },
}
/// One folder of a music library the viewer may play.
#[derive(Debug, Clone)]
pub struct MusicFolder {
    pub library: LibraryId,
    pub library_name: String,
    directory: PathBuf,
    index: Arc<Index>,
}
impl MusicFolder {
    pub fn albums(&self) -> &[Album] {
        &self.index.albums
    }
    /// The file behind a track or artwork ID, if it is still inside this folder.
    pub fn file(&self, asset: &str) -> Option<PathBuf> {
        let file = self.index.files.get(asset)?;
        let resolved = fs::canonicalize(file).ok()?;
        (resolved == *file && resolved.starts_with(&self.directory)).then_some(resolved)
    }
    /// The picture behind an artwork ID: a file in the folder, or one inside a song.
    pub fn artwork(&self, asset: &str) -> Option<MusicAsset> {
        if let Some(file) = self.file(asset) {
            return Some(MusicAsset::File(file));
        }
        let song = self.index.covers.get(asset)?;
        let resolved = fs::canonicalize(song).ok()?;
        (resolved == *song && resolved.starts_with(&self.directory))
            .then(|| cover_inside(&resolved))
            .flatten()
    }
}
#[derive(Debug, Default)]
pub(crate) struct Index {
    albums: Vec<Album>,
    files: HashMap<String, PathBuf>,
    /// Songs whose own picture is the cover of their album, by artwork ID.
    covers: HashMap<String, PathBuf>,
}
/// Whether a song holds a picture, and when the song was last changed. Pictures are large
/// and folders are read again every few minutes, so each song is only searched once.
type KnownPictures = Mutex<HashMap<PathBuf, (SystemTime, bool)>>;
type CachedIndex = Arc<Mutex<Option<(Instant, Arc<Index>)>>>;
#[derive(Debug, Default)]
pub(crate) struct MusicCatalog {
    directories: Mutex<HashMap<PathBuf, CachedIndex>>,
    grants: MediaGrants<Index>,
    pictures: KnownPictures,
}
impl MusicCatalog {
    fn cache(&self, dir: &Path) -> CachedIndex {
        self.directories
            .lock()
            .entry(dir.to_owned())
            .or_default()
            .clone()
    }

    fn index(&self, dir: &Path) -> Result<Arc<Index>> {
        let cache = self.cache(dir);
        let mut entry = cache.lock();
        if let Some((when, index)) = &*entry
            && when.elapsed() < Duration::from_secs(120)
        {
            return Ok(index.clone());
        }
        let mut progress = LibraryWalkProgress::default();
        let index = Arc::new(scan(dir, &self.pictures, &mut progress, &mut |_| Ok(()))?);
        if progress.unreadable_directories > 0 {
            return Ok(entry.as_ref().map_or(index, |(_, prior)| prior.clone()));
        }
        *entry = Some((Instant::now(), index.clone()));
        Ok(index)
    }
    pub(crate) fn refresh(
        &self,
        root_id: LibraryId,
        paths: &[String],
        observer: &mut impl LibraryScanObserver,
    ) -> Result<LibraryScanExecutionReport> {
        let mut progress = LibraryWalkProgress::default();
        let mut discovered = 0;
        let mut unchanged = 0;
        let mut unavailable = 0;
        for path in paths {
            let dir = fs::canonicalize(path)?;
            let cache = self.cache(&dir);
            let mut entry = cache.lock();
            let unreadable_before = progress.unreadable_directories;
            let index = scan(&dir, &self.pictures, &mut progress, &mut |progress| {
                if observer.is_cancel_requested()? {
                    bail!("library scan cancelled");
                }
                observer.on_progress(progress)
            })?;
            if progress.unreadable_directories > unreadable_before {
                continue;
            }
            let previous = entry.as_ref().map(|(_, index)| index);
            for track in index.albums.iter().flat_map(|a| &a.tracks) {
                if previous.is_some_and(|old| old.files.contains_key(&track.id)) {
                    unchanged += 1;
                } else {
                    discovered += 1;
                }
            }
            if let Some(old) = previous {
                unavailable += old
                    .albums
                    .iter()
                    .flat_map(|a| &a.tracks)
                    .filter(|t| !index.files.contains_key(&t.id))
                    .count() as u32;
            }
            *entry = Some((Instant::now(), Arc::new(index)));
        }
        Ok(LibraryScanExecutionReport {
            walk_summary: LibraryWalkSummary {
                directories_visited: progress.directories_visited,
                files_examined: progress.files_examined,
                candidates_accepted: progress.candidates_accepted,
                items_ignored: progress.items_ignored,
                unreadable_directories: progress.unreadable_directories,
                depth_cap_hits: 0,
            },
            report: LibraryScanReport {
                root_id,
                discovered_sources: discovered,
                unchanged_sources: unchanged,
                unavailable_sources: unavailable,
                changed_sources: 0,
                moved_sources: 0,
                pending_probe_sources: 0,
                ambiguous_move_fallbacks_attempted: 0,
                ambiguous_move_fallbacks_resolved: 0,
            },
        })
    }
}

pub(crate) fn file_id(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}
pub(crate) fn is_audio(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "flac" | "mp3" | "m4a" | "aac" | "ogg" | "opus" | "wav" | "aiff" | "aif" | "mp4a"
    )
}
fn basename(p: &Path) -> &str {
    p.file_name().and_then(|n| n.to_str()).unwrap_or_default()
}
/// The front cover inside a song, or else its first picture.
fn cover_inside(song: &Path) -> Option<MusicAsset> {
    let media = Probe::open(song).ok()?.read().ok()?;
    let pictures = || media.tags().iter().flat_map(|tag| tag.pictures());
    let picture = pictures()
        .find(|picture| picture.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures().next())?;
    let data = picture.data();
    // Files often name the wrong type, so the picture itself decides.
    let mime = match data {
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => return None,
    };
    Some(MusicAsset::Picture { mime, data: data.to_vec() })
}

/// An artwork ID for the picture inside `song`, if it has one. The ID changes with the song,
/// so that apps don't keep showing an old cover.
fn embedded_cover_id(song: &Path, known: &KnownPictures) -> Option<String> {
    let changed = fs::metadata(song).and_then(|file| file.modified()).ok()?;
    let earlier = known.lock().get(song).copied();
    let has_picture = match earlier {
        Some((when, has_picture)) if when == changed => has_picture,
        _ => {
            let has_picture = cover_inside(song).is_some();
            known.lock().insert(song.to_owned(), (changed, has_picture));
            has_picture
        }
    };
    let stamp = changed.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
    has_picture.then(|| {
        let identity = format!("cover\0{stamp}\0{}", file_id(song));
        format!("{:x}", Sha256::digest(identity.as_bytes()))
    })
}

fn scan(
    root: &Path,
    known_pictures: &KnownPictures,
    progress: &mut LibraryWalkProgress,
    observe: &mut impl FnMut(&LibraryWalkProgress) -> Result<()>,
) -> Result<Index> {
    let mut index = Index::default();
    let mut grouped: BTreeMap<(String, String), Vec<(u32, u32, PathBuf, Track)>> = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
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
        let mut incomplete = false;
        for entry in entries {
            let Ok(entry) = entry else {
                incomplete = true;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                incomplete = true;
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                dirs.push(path);
                continue;
            }
            progress.files_examined += 1;
            if progress.files_examined % 16 == 0 {
                observe(progress)?;
            }
            if !kind.is_file() || !is_audio(&path) {
                progress.items_ignored += 1;
                continue;
            }
            progress.candidates_accepted += 1;
            let media = Probe::open(&path).ok().and_then(|p| {
                p.options(lofty::config::ParseOptions::new().read_cover_art(false))
                    .read()
                    .ok()
            });
            let tag = media
                .as_ref()
                .and_then(|f| f.primary_tag().or_else(|| f.first_tag()));
            let folder_artist = dir
                .strip_prefix(root)
                .ok()
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let artist = tag
                .and_then(Accessor::artist)
                .map(|s| s.into_owned())
                .unwrap_or_else(|| folder_artist.into());
            let album_artist = tag
                .and_then(|t| t.get_string(&ItemKey::AlbumArtist))
                .unwrap_or(&artist)
                .to_owned();
            let album = tag
                .and_then(Accessor::album)
                .map(|s| s.into_owned())
                .unwrap_or_else(|| basename(&dir).into());
            let title = tag
                .and_then(Accessor::title)
                .map(|s| s.into_owned())
                .unwrap_or_else(|| {
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
            let id = file_id(&path);
            let duration_ms = media
                .as_ref()
                .map(|m| m.properties().duration().as_millis() as i64)
                .filter(|v| *v > 0);
            let track = Track {
                id: id.clone(),
                title,
                artist,
                duration_ms,
                bitrate_kbps: media.as_ref().and_then(|f| f.properties().audio_bitrate()),
                format: path
                    .extension()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default()
                    .to_uppercase(),
                lyrics: tag
                    .and_then(|t| t.get_string(&ItemKey::Lyrics))
                    .map(str::to_owned),
                stream_url: id.clone(),
                disc: tag.and_then(Accessor::disk).unwrap_or(1),
                number: tag.and_then(Accessor::track).unwrap_or(0),
                year: tag.and_then(Accessor::year).filter(|year| *year > 0),
                genre: tag
                    .and_then(Accessor::genre)
                    .map(|genre| genre.trim().to_owned())
                    .filter(|genre| !genre.is_empty()),
                channels: media.as_ref().and_then(|f| f.properties().channels()),
                sample_rate: media.as_ref().and_then(|f| f.properties().sample_rate()),
            };
            index.files.insert(id, path.clone());
            grouped.entry((album_artist, album)).or_default().push((
                track.disc,
                track.number,
                path,
                track,
            ));
        }
        progress.unreadable_directories += u64::from(incomplete);
    }
    for ((artist, title), mut tracks) in grouped {
        tracks.sort_by(|a, b| (&a.0, &a.1, &a.2).cmp(&(&b.0, &b.1, &b.2)));
        let album_dir = tracks[0].2.parent().unwrap_or(root);
        let artwork_url = [
            "cover.jpg",
            "cover.png",
            "folder.jpg",
            "folder.png",
            "front.jpg",
        ]
        .iter()
        .map(|name| album_dir.join(name))
        .find(|p| p.symlink_metadata().is_ok_and(|m| m.is_file()))
        .map(|p| {
            let id = file_id(&p);
            index.files.insert(id.clone(), p);
            id
        })
        .or_else(|| {
            // The first songs decide: an album whose songs have a picture has it in each of them.
            tracks.iter().take(3).find_map(|(_, _, song, _)| {
                let id = embedded_cover_id(song, known_pictures)?;
                index.covers.insert(id.clone(), song.clone());
                Some(id)
            })
        });
        let identity = format!("{}\0{artist}\0{title}", file_id(root));
        index.albums.push(Album {
            id: format!("{:x}", Sha256::digest(identity.as_bytes())),
            artist,
            title,
            artwork_url,
            tracks: tracks.into_iter().map(|(_, _, _, t)| t).collect(),
        });
    }
    observe(progress)?;
    Ok(index)
}

impl App {
    pub fn library_music_inventory(
        &self,
        actor: &ActorContext,
        root_id: LibraryId,
    ) -> Result<Vec<Album>> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        let roots = self.library_roots(actor)?;
        if !roots
            .iter()
            .any(|root| root.id == root_id && root.collection_type.as_deref() == Some("music"))
        {
            bail!("Music library unavailable");
        }
        let mut albums = Vec::new();
        for path in self.library_root_paths(actor, root_id)? {
            albums.extend(
                self.library
                    .music
                    .index(&fs::canonicalize(path)?)?
                    .albums
                    .iter()
                    .cloned(),
            );
        }
        albums.sort_by(|a, b| (&a.artist, &a.title, &a.id).cmp(&(&b.artist, &b.title, &b.id)));
        albums.dedup_by(|a, b| a.id == b.id);
        Ok(albums)
    }

    pub fn music_albums(&self, actor: &ActorContext) -> Result<Vec<Album>> {
        let session = actor
            .session_id()
            .ok_or_else(|| anyhow!("Sign in to browse music"))?;
        let mut albums = Vec::new();
        for folder in self.music_folders(actor)? {
            let ticket = self.library.music.grants.issue(
                session,
                folder.library,
                folder.directory,
                folder.index.clone(),
            )?;
            for mut album in folder.index.albums.clone() {
                let url = |id: &str| format!("/media/music/{ticket}/{id}");
                album.artwork_url = album.artwork_url.map(|id| url(&id));
                for track in &mut album.tracks {
                    track.stream_url = url(&track.id);
                }
                albums.push(album);
            }
        }
        albums.sort_by(|a, b| (&a.artist, &a.title, &a.id).cmp(&(&b.artist, &b.title, &b.id)));
        albums.dedup_by(|a, b| a.id == b.id);
        Ok(albums)
    }
    /// Every music folder this account may play, with its indexed albums.
    pub fn music_folders(&self, actor: &ActorContext) -> Result<Vec<MusicFolder>> {
        self.playable_folders(actor, "music")?
            .into_iter()
            .map(|(root, directory)| {
                Ok(MusicFolder {
                    library: root.id,
                    library_name: root.name,
                    index: self.library.music.index(&directory)?,
                    directory,
                })
            })
            .collect()
    }
    /// Whether this account may save copies from the library.
    pub fn can_download_music(&self, actor: &ActorContext, library: LibraryId) -> bool {
        self.authz.can_download_library(actor, library).is_ok()
    }
    pub fn music_asset(&self, ticket: Uuid, asset: &str, remote: bool) -> Result<MusicAsset> {
        let grant = self.library.music.grants.get(ticket)?;
        self.ensure_media_grant(&grant, "music", remote)?;
        let cover = grant.index.covers.get(asset);
        let file = cover
            .or_else(|| grant.index.files.get(asset))
            .ok_or_else(|| anyhow!("Unknown music asset"))?;
        let resolved = fs::canonicalize(file)?;
        if resolved != *file || !resolved.starts_with(&grant.directory) {
            bail!("Music asset moved");
        }
        if cover.is_some() {
            return cover_inside(&resolved).ok_or_else(|| anyhow!("This song has no picture"));
        }
        Ok(MusicAsset::File(resolved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_music_refresh_keeps_previous_tracks() -> Result<()> {
        struct DisconnectFolder(PathBuf);
        impl LibraryScanObserver for DisconnectFolder {
            fn on_progress(&mut self, progress: &LibraryWalkProgress) -> Result<()> {
                if progress.directories_visited == 1 && self.0.exists() {
                    fs::rename(&self.0, self.0.with_file_name("disconnected"))?;
                }
                Ok(())
            }
        }

        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let album = root.join("album");
        fs::create_dir(&album)?;
        fs::write(album.join("track.mp3"), b"fixture")?;
        let catalog = MusicCatalog::default();
        let before = catalog.index(&root)?;
        let report = catalog.refresh(
            LibraryId::new(),
            &[root.to_string_lossy().into_owned()],
            &mut DisconnectFolder(album),
        )?;
        assert_eq!(report.walk_summary.unreadable_directories, 1);
        assert_eq!(report.report.unavailable_sources, 0);
        assert!(Arc::ptr_eq(&before, &catalog.index(&root)?));
        Ok(())
    }
}
