//! Games libraries: user-supplied ROMs played in the bundled browser emulator.
//!
//! Like music, games are indexed in memory per library folder and served
//! through short-lived, session-bound tickets. VOLT never ships ROMs or BIOS
//! files; it only finds the ones the owner placed in the library folder.

use super::{ActorContext, App, LibraryId, SessionId};
use crate::library::model::{LibraryScanReport, LibraryWalkProgress, LibraryWalkSummary};
use crate::library::service::{LibraryScanExecutionReport, LibraryScanObserver};
use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub const GAMES_COLLECTION_TYPE: &str = "games";

/// A console the bundled emulator can run, keyed by the emulator's system id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameSystem {
    pub id: &'static str,
    pub name: &'static str,
    /// Extensions that identify this system on their own.
    extensions: &'static [&'static str],
    /// Folder names (lower case, letters and digits only) that mark a folder of
    /// this system's games, so archives and disc images inside it are accepted.
    folders: &'static [&'static str],
    /// BIOS file names the emulator can use, best first.
    bios: &'static [&'static str],
}

/// Extensions accepted only inside a folder named after a system.
const CONTAINER_EXTENSIONS: &[&str] = &["zip", "7z", "bin", "iso", "img", "cue", "m3u"];

pub const GAME_SYSTEMS: &[GameSystem] = &[
    GameSystem {
        id: "nes",
        name: "NES",
        extensions: &["nes", "fds", "unf", "unif"],
        folders: &["nes", "famicom", "nintendo", "nintendoentertainmentsystem"],
        bios: &["disksys.rom"],
    },
    GameSystem {
        id: "snes",
        name: "Super Nintendo",
        extensions: &["sfc", "smc"],
        folders: &["snes", "superfamicom", "supernintendo", "sfc"],
        bios: &[],
    },
    GameSystem {
        id: "gb",
        name: "Game Boy",
        extensions: &["gb", "gbc"],
        folders: &["gb", "gbc", "gameboy", "gameboycolor"],
        bios: &[],
    },
    GameSystem {
        id: "gba",
        name: "Game Boy Advance",
        extensions: &["gba"],
        folders: &["gba", "gameboyadvance"],
        bios: &["gba_bios.bin"],
    },
    GameSystem {
        id: "n64",
        name: "Nintendo 64",
        extensions: &["n64", "z64", "v64"],
        folders: &["n64", "nintendo64"],
        bios: &[],
    },
    GameSystem {
        id: "nds",
        name: "Nintendo DS",
        extensions: &["nds"],
        folders: &["nds", "nintendods", "ds"],
        bios: &[],
    },
    GameSystem {
        id: "vb",
        name: "Virtual Boy",
        extensions: &["vb", "vboy"],
        folders: &["vb", "virtualboy"],
        bios: &[],
    },
    GameSystem {
        id: "segaMS",
        name: "Master System",
        extensions: &["sms"],
        folders: &["sms", "mastersystem", "segamastersystem"],
        bios: &[],
    },
    GameSystem {
        id: "segaMD",
        name: "Mega Drive / Genesis",
        extensions: &["md", "gen", "smd"],
        folders: &["md", "genesis", "megadrive", "segagenesis", "segamegadrive"],
        bios: &[],
    },
    GameSystem {
        id: "segaGG",
        name: "Game Gear",
        extensions: &["gg"],
        folders: &["gg", "gamegear", "segagamegear"],
        bios: &[],
    },
    GameSystem {
        id: "psx",
        name: "PlayStation",
        extensions: &["chd", "pbp"],
        folders: &["psx", "ps1", "playstation", "sonyplaystation"],
        bios: &[
            "scph5501.bin",
            "scph5500.bin",
            "scph5502.bin",
            "scph1001.bin",
            "scph7001.bin",
        ],
    },
    GameSystem {
        id: "pce",
        name: "PC Engine / TurboGrafx-16",
        extensions: &["pce"],
        folders: &["pce", "pcengine", "turbografx", "turbografx16", "tg16"],
        bios: &[],
    },
    GameSystem {
        id: "atari2600",
        name: "Atari 2600",
        extensions: &["a26"],
        folders: &["atari2600", "2600"],
        bios: &[],
    },
    GameSystem {
        id: "atari7800",
        name: "Atari 7800",
        extensions: &["a78"],
        folders: &["atari7800", "7800"],
        bios: &[],
    },
    GameSystem {
        id: "lynx",
        name: "Atari Lynx",
        extensions: &["lnx"],
        folders: &["lynx", "atarilynx"],
        bios: &["lynxboot.img"],
    },
    GameSystem {
        id: "ngp",
        name: "Neo Geo Pocket",
        extensions: &["ngp", "ngc"],
        folders: &["ngp", "ngpc", "neogeopocket", "neogeopocketcolor"],
        bios: &[],
    },
    GameSystem {
        id: "ws",
        name: "WonderSwan",
        extensions: &["ws", "wsc"],
        folders: &["ws", "wsc", "wonderswan", "wonderswancolor"],
        bios: &[],
    },
];

pub fn game_system(id: &str) -> Option<&'static GameSystem> {
    GAME_SYSTEMS.iter().find(|system| system.id == id)
}

#[derive(Debug, Clone)]
pub struct Game {
    pub id: String,
    pub title: String,
    pub file_name: String,
    pub system: &'static GameSystem,
    pub size_bytes: u64,
    pub artwork_url: Option<String>,
    pub rom_url: String,
    pub bios_url: Option<String>,
}

#[derive(Debug, Default)]
struct Index {
    games: Vec<Game>,
    files: HashMap<String, PathBuf>,
}
type CachedIndex = Arc<Mutex<Option<(Instant, Arc<Index>)>>>;

#[derive(Debug, Clone)]
struct Grant {
    session: SessionId,
    root: LibraryId,
    directory: PathBuf,
    index: Arc<Index>,
    expires: Instant,
}

#[derive(Debug, Default)]
pub(crate) struct GameCatalog {
    directories: Mutex<HashMap<PathBuf, CachedIndex>>,
    grants: Mutex<HashMap<Uuid, Grant>>,
}

impl GameCatalog {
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
        let index = Arc::new(scan(dir, &mut LibraryWalkProgress::default(), &mut |_| {
            Ok(())
        })?);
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
        let (mut discovered, mut unchanged, mut unavailable) = (0, 0, 0);
        for path in paths {
            let dir = fs::canonicalize(path)?;
            let cache = self.cache(&dir);
            let mut entry = cache.lock();
            let index = scan(&dir, &mut progress, &mut |progress| {
                if observer.is_cancel_requested()? {
                    bail!("library scan cancelled");
                }
                observer.on_progress(progress)
            })?;
            let previous = entry.as_ref().map(|(_, index)| index);
            for game in &index.games {
                if previous.is_some_and(|old| old.files.contains_key(&game.id)) {
                    unchanged += 1;
                } else {
                    discovered += 1;
                }
            }
            if let Some(old) = previous {
                unavailable += old
                    .games
                    .iter()
                    .filter(|g| !index.files.contains_key(&g.id))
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

    fn issue(
        &self,
        session: SessionId,
        root: LibraryId,
        directory: PathBuf,
        index: Arc<Index>,
    ) -> Result<Uuid> {
        let mut grants = self.grants.lock();
        let now = Instant::now();
        grants.retain(|_, grant| grant.expires > now);
        let expires = now + Duration::from_secs(12 * 3600);
        if let Some((id, grant)) = grants
            .iter_mut()
            .find(|(_, g)| g.root == root && g.session == session && g.directory == directory)
        {
            grant.expires = expires;
            grant.index = index;
            return Ok(*id);
        }
        if grants.len() >= 8192 {
            bail!("Too many active game sessions");
        }
        let mut bytes = [0u8; 16];
        aws_lc_rs::rand::fill(&mut bytes).map_err(|_| anyhow!("Cannot issue game grant"))?;
        let id = Uuid::from_bytes(bytes);
        grants.insert(
            id,
            Grant {
                session,
                root,
                directory,
                index,
                expires,
            },
        );
        Ok(id)
    }
}

fn file_id(path: &Path) -> String {
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn folder_key(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn is_bios_folder(dir: &Path, root: &Path) -> bool {
    dir.strip_prefix(root).is_ok_and(|relative| {
        relative
            .components()
            .any(|part| folder_key(&part.as_os_str().to_string_lossy()) == "bios")
    })
}

const ARTWORK_FOLDERS: &[&str] = &["boxart", "covers", "namedboxarts", "media", "images"];

fn is_artwork_folder(name: &str) -> bool {
    ARTWORK_FOLDERS.contains(&folder_key(name).as_str())
}

/// Identifies the system for a file, using the nearest folder named after a
/// system first and the file extension second. Returns `None` for anything
/// that is not a game the emulator can run.
pub fn detect_system(path: &Path, root: &Path) -> Option<&'static GameSystem> {
    let ext = extension(path);
    let folder_system = path
        .parent()
        .and_then(|parent| parent.strip_prefix(root).ok())
        .and_then(|relative| {
            relative.components().rev().find_map(|part| {
                let key = folder_key(&part.as_os_str().to_string_lossy());
                GAME_SYSTEMS
                    .iter()
                    .find(|system| system.folders.contains(&key.as_str()))
            })
        });
    let by_extension = GAME_SYSTEMS
        .iter()
        .find(|system| system.extensions.contains(&ext.as_str()));
    match (folder_system, by_extension) {
        // `.gbc` in a "gb" folder and similar stay with the folder's system.
        (Some(folder), Some(_)) if folder.extensions.contains(&ext.as_str()) => Some(folder),
        (_, Some(system)) => Some(system),
        (Some(folder), None) if CONTAINER_EXTENSIONS.contains(&ext.as_str()) => Some(folder),
        _ => None,
    }
}

pub(crate) fn is_game_file(path: &Path, root: &Path) -> bool {
    detect_system(path, root).is_some()
}

/// Turns "Super Game (USA) [!]" into "Super Game".
pub fn display_title(stem: &str) -> String {
    let mut title = stem.trim().to_owned();
    loop {
        let trimmed = title.trim_end();
        let Some(close) = trimmed.chars().last().filter(|c| *c == ')' || *c == ']') else {
            break;
        };
        let open = if close == ')' { '(' } else { '[' };
        let Some(start) = trimmed.rfind(open) else {
            break;
        };
        if start == 0 {
            break;
        }
        title = trimmed[..start].trim_end().to_owned();
    }
    if title.is_empty() {
        stem.trim().to_owned()
    } else {
        title
    }
}

fn find_artwork(rom: &Path, root: &Path) -> Option<PathBuf> {
    let stem = rom.file_stem()?.to_string_lossy().into_owned();
    let dir = rom.parent()?;
    let mut folders = vec![dir.to_owned()];
    if let Ok(entries) = fs::read_dir(dir) {
        folders.extend(
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter(|e| is_artwork_folder(&e.file_name().to_string_lossy()))
                .map(|e| e.path()),
        );
    }
    let stem = stem.as_str();
    folders
        .iter()
        .flat_map(|folder| {
            ["png", "jpg", "jpeg", "webp"]
                .iter()
                .map(move |ext| folder.join(format!("{stem}.{ext}")))
        })
        .find(|p| p.starts_with(root) && p.symlink_metadata().is_ok_and(|m| m.is_file()))
}

fn scan(
    root: &Path,
    progress: &mut LibraryWalkProgress,
    observe: &mut impl FnMut(&LibraryWalkProgress) -> Result<()>,
) -> Result<Index> {
    let mut index = Index::default();
    let mut bios: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut found: Vec<(PathBuf, &'static GameSystem, u64)> = Vec::new();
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
        let in_bios_folder = is_bios_folder(&dir, root);
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if !is_artwork_folder(&entry.file_name().to_string_lossy()) {
                    dirs.push(path);
                }
                continue;
            }
            progress.files_examined += 1;
            if progress.files_examined % 16 == 0 {
                observe(progress)?;
            }
            if !kind.is_file() {
                progress.items_ignored += 1;
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if GAME_SYSTEMS.iter().any(|s| s.bios.contains(&name.as_str())) {
                bios.entry(name).or_insert(path);
                continue;
            }
            if in_bios_folder {
                progress.items_ignored += 1;
                continue;
            }
            // Multi-file discs: the .bin tracks belong to a .cue, and the
            // emulator can't follow a .cue across separate downloads.
            let ext = extension(&path);
            if ext == "bin" && path.with_extension("cue").is_file() {
                progress.items_ignored += 1;
                continue;
            }
            if ext == "cue" {
                progress.items_ignored += 1;
                continue;
            }
            let Some(system) = detect_system(&path, root) else {
                progress.items_ignored += 1;
                continue;
            };
            progress.candidates_accepted += 1;
            let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
            found.push((path, system, size));
        }
    }

    let bios_ids: HashMap<&'static str, String> = GAME_SYSTEMS
        .iter()
        .filter_map(|system| {
            let path = system.bios.iter().find_map(|name| bios.get(*name))?;
            let id = file_id(path);
            index.files.insert(id.clone(), path.clone());
            Some((system.id, id))
        })
        .collect();

    for (path, system, size_bytes) in found {
        let id = file_id(&path);
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let artwork_url = find_artwork(&path, root).map(|art| {
            let art_id = file_id(&art);
            index.files.insert(art_id.clone(), art);
            art_id
        });
        index.games.push(Game {
            id: id.clone(),
            title: display_title(&stem),
            file_name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            system,
            size_bytes,
            artwork_url,
            rom_url: id.clone(),
            bios_url: bios_ids.get(system.id).cloned(),
        });
        index.files.insert(id, path);
    }
    index
        .games
        .sort_by(|a, b| (a.system.name, &a.title, &a.id).cmp(&(b.system.name, &b.title, &b.id)));
    observe(progress)?;
    Ok(index)
}

impl App {
    /// Games the signed-in profile may play, with session-bound file URLs.
    pub fn games(&self, actor: &ActorContext) -> Result<Vec<Game>> {
        let session = actor
            .session_id()
            .ok_or_else(|| anyhow!("Sign in to browse games"))?;
        if !self.content_filter_for_actor(actor)?.allows(None) {
            return Ok(Vec::new());
        }
        let mut games = Vec::new();
        for root in self.library_roots(actor)? {
            if !root.enabled
                || root.collection_type.as_deref() != Some(GAMES_COLLECTION_TYPE)
                || self.authz.can_play_library(actor, root.id).is_err()
            {
                continue;
            }
            for folder in self.library_root_paths(actor, root.id)? {
                let dir = fs::canonicalize(&folder)
                    .map_err(|e| anyhow!("Cannot open games folder {folder}: {e}"))?;
                let index = self.library.games.index(&dir)?;
                let ticket = self
                    .library
                    .games
                    .issue(session, root.id, dir, index.clone())?;
                let url = |id: &str| format!("/media/games/{ticket}/{id}");
                for mut game in index.games.clone() {
                    game.rom_url = url(&game.rom_url);
                    game.artwork_url = game.artwork_url.map(|id| url(&id));
                    game.bios_url = game.bios_url.map(|id| url(&id));
                    games.push(game);
                }
            }
        }
        games.sort_by(|a, b| {
            (a.system.name, &a.title, &a.id).cmp(&(b.system.name, &b.title, &b.id))
        });
        games.dedup_by(|a, b| a.id == b.id);
        Ok(games)
    }

    pub fn game_asset(&self, ticket: Uuid, asset: &str, remote: bool) -> Result<PathBuf> {
        let grant = self
            .library
            .games
            .grants
            .lock()
            .get(&ticket)
            .filter(|g| g.expires > Instant::now())
            .cloned()
            .ok_or_else(|| anyhow!("Game session expired"))?;
        let actor = self
            .identity
            .actor_for_active_session(grant.session, remote)?;
        self.authz
            .can_play_library(&actor, grant.root)
            .map_err(|e| anyhow!(e.to_string()))?;
        if !self.content_filter_for_actor(&actor)?.allows(None)
            || !self.library_roots(&actor)?.iter().any(|r| {
                r.id == grant.root
                    && r.enabled
                    && r.collection_type.as_deref() == Some(GAMES_COLLECTION_TYPE)
            })
            || !self
                .library_root_paths(&actor, grant.root)?
                .iter()
                .filter_map(|p| fs::canonicalize(p).ok())
                .any(|p| p == grant.directory)
        {
            bail!("Games library unavailable");
        }
        let file = grant
            .index
            .files
            .get(asset)
            .ok_or_else(|| anyhow!("Unknown game file"))?;
        let resolved = fs::canonicalize(file)?;
        if resolved != *file || !resolved.starts_with(&grant.directory) {
            bail!("Game file moved");
        }
        Ok(resolved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_systems_by_extension_and_folder() {
        let root = Path::new("/games");
        let system = |p: &str| detect_system(Path::new(p), root).map(|s| s.id);
        assert_eq!(system("/games/Mario.nes"), Some("nes"));
        assert_eq!(system("/games/Zelda.GBA"), Some("gba"));
        assert_eq!(system("/games/PlayStation/Crash.zip"), Some("psx"));
        assert_eq!(system("/games/Sega Genesis/Sonic.zip"), Some("segaMD"));
        assert_eq!(system("/games/Game Boy/Tetris.gbc"), Some("gb"));
        assert_eq!(system("/games/Loose.zip"), None);
        assert_eq!(system("/games/readme.txt"), None);
        assert_eq!(system("/games/N64/notes.txt"), None);
    }

    #[test]
    fn strips_dump_tags_from_titles() {
        assert_eq!(display_title("Super Game (USA) [!]"), "Super Game");
        assert_eq!(display_title("Plain"), "Plain");
        assert_eq!(display_title("(Proto)"), "(Proto)");
    }

    #[test]
    fn indexes_games_artwork_and_bios_but_skips_cue_tracks() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = fs::canonicalize(temp.path())?;
        fs::create_dir_all(root.join("NES/boxart"))?;
        fs::create_dir_all(root.join("psx"))?;
        fs::create_dir_all(root.join("BIOS"))?;
        fs::write(root.join("NES/Hero (USA).nes"), b"rom")?;
        fs::write(root.join("NES/boxart/Hero (USA).png"), b"art")?;
        fs::write(root.join("psx/Disc.cue"), b"cue")?;
        fs::write(root.join("psx/Disc.bin"), b"track")?;
        fs::write(root.join("psx/Other.chd"), b"chd")?;
        fs::write(root.join("BIOS/SCPH5501.BIN"), b"bios")?;
        fs::write(root.join("BIOS/unknown.bin"), b"nope")?;
        let index = scan(&root, &mut LibraryWalkProgress::default(), &mut |_| Ok(()))?;
        let titles: Vec<_> = index
            .games
            .iter()
            .map(|g| (g.system.id, g.title.as_str()))
            .collect();
        assert_eq!(titles, vec![("nes", "Hero"), ("psx", "Other")]);
        assert!(index.games[0].artwork_url.is_some());
        assert!(index.games[0].bios_url.is_none());
        let psx_bios = index.games[1].bios_url.as_ref().expect("psx bios");
        assert!(index.files[psx_bios].ends_with("SCPH5501.BIN"));
        Ok(())
    }
}
