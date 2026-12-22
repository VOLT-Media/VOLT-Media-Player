//! Artwork is downloaded and encoded during hydration, never during a browse request.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::AppConfig;
use crate::parallel::Gate;

pub const CACHE_ROUTE: &str = "/artwork/cache/";
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// TMDB's picture server allows about 20 connections from one address. There are two
/// caches (one for each metadata source), and people browse from the same address.
const DOWNLOADS_AT_ONCE: usize = 8;
/// Encoding uses a whole processor core for each picture, so one stays free for playback.
static ENCODERS: LazyLock<Gate> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(2, usize::from);
    Gate::new(cores.saturating_sub(1).clamp(1, 8))
});

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ProviderArtwork {
    pub kind: String,
    pub url: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct ArtworkCache {
    root: PathBuf,
    ffmpeg: Option<PathBuf>,
    http: Client,
    downloads: Arc<Gate>,
    presentation_lock: std::sync::Arc<std::sync::Mutex<()>>,
    /// A configured TMDB image mirror, as an origin such as `https://images.example`.
    image_mirror: Option<String>,
}

/// The picture of a title that is being replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtworkVariant {
    Poster,
    Background,
}

impl ArtworkVariant {
    pub const ALL: [Self; 2] = [Self::Poster, Self::Background];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Background => "background",
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            Self::Poster => "poster.webp",
            Self::Background => "background.webp",
        }
    }

    fn width(self) -> u32 {
        match self {
            Self::Poster => 600,
            Self::Background => 1920,
        }
    }
}

/// Where each picture of an edited bundle comes from. Saved beside the pictures so a
/// refresh can replace the others and keep the ones an admin chose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct CustomArtwork {
    poster: Option<String>,
    background: Option<String>,
}

impl CustomArtwork {
    fn digest(&self, variant: ArtworkVariant) -> Option<&str> {
        match variant {
            ArtworkVariant::Poster => self.poster.as_deref(),
            ArtworkVariant::Background => self.background.as_deref(),
        }
    }

    fn set(&mut self, variant: ArtworkVariant, digest: String) {
        match variant {
            ArtworkVariant::Poster => self.poster = Some(digest),
            ArtworkVariant::Background => self.background = Some(digest),
        }
    }
}

impl ArtworkCache {
    pub fn root(config: &AppConfig) -> PathBuf {
        config
            .database_path
            .parent()
            .unwrap_or(Path::new("data"))
            .join("artwork")
    }

    pub fn new(config: &AppConfig) -> Result<Self> {
        Ok(Self {
            root: Self::root(config),
            presentation_lock: Default::default(),
            downloads: Arc::new(Gate::new(DOWNLOADS_AT_ONCE)),
            image_mirror: config
                .tmdb_image_base_url
                .as_deref()
                .and_then(|url| reqwest::Url::parse(url).ok())
                .map(|url| url.origin().ascii_serialization()),
            ffmpeg: crate::media_runtime::process::resolve_tool_path(
                config, "ffmpeg", config.media_ffmpeg_path.as_deref(),
            ).path,
            http: Client::builder()
                .timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        })
    }

    pub fn hydrate(&self, poster: &str, artworks: &[ProviderArtwork], series: bool) -> Result<Option<String>> {
        let background = select_background(artworks, series);
        if poster.is_empty() {
            return Ok(None);
        }
        let identity = format!(
            "webp-v1\n{poster}\n{}",
            background.map_or("", |art| art.url.as_str())
        );
        let key = format!("{:x}", Sha256::digest(identity.as_bytes()));
        let directory = self.root.join(&key);
        let marker = directory.join("complete.json");
        if !marker.is_file() {
            fs::create_dir_all(&self.root)?;
            let temporary = self.root.join(format!(".{}", uuid::Uuid::now_v7()));
            fs::create_dir(&temporary)?;
            let outcome: Result<()> = (|| {
                self.encode(poster, &temporary, "poster", 600)?;
                if let Some(background) = background {
                    self.encode(&background.url, &temporary, "background", 1920)?;
                }
                fs::write(
                    temporary.join("complete.json"),
                    serde_json::to_vec(&serde_json::json!({
                        "format": "webp", "version": 1, "hasBackground": background.is_some(),
                    }))?,
                )?;
                // Publish a complete bundle atomically; another hydration may have won the race.
                match fs::rename(&temporary, &directory) {
                    Ok(()) => Ok(()),
                    Err(_) if marker.is_file() => Ok(()),
                    Err(error) => Err(error.into()),
                }
            })();
            if temporary.is_dir() {
                let _ = fs::remove_dir_all(&temporary);
            }
            outcome?;
        }
        Ok(Some(format!("{CACHE_ROUTE}{key}/poster.webp")))
    }

    /// Immutable, content-addressed image variants (episode stills and transparent logos).
    pub fn hydrate_image(&self, url: &str, width: u32) -> Result<Option<String>> {
        if url.trim().is_empty() { return Ok(None); }
        let key = format!("{:x}", Sha256::digest(format!("single-webp-v1:{width}:{url}").as_bytes()));
        let directory = self.root.join(&key);
        if !directory.join("image.webp").is_file() {
            fs::create_dir_all(&self.root)?;
            let temporary = self.root.join(format!(".{}", uuid::Uuid::now_v7()));
            fs::create_dir(&temporary)?;
            let outcome = self.encode(url, &temporary, "image", width).and_then(|()| {
                match fs::rename(&temporary, &directory) {
                    Ok(()) => Ok(()),
                    Err(_) if directory.join("image.webp").is_file() => Ok(()),
                    Err(error) => Err(error.into()),
                }
            });
            if temporary.is_dir() { let _ = fs::remove_dir_all(&temporary); }
            outcome?;
        }
        Ok(Some(format!("{CACHE_ROUTE}{key}/image.webp")))
    }

    /// Saves episode pictures, a few at a time so a large show stays bounded. `stills` maps
    /// "season:episode" to the picture's address.
    pub fn hydrate_stills(&self, poster: &str, stills: &std::collections::BTreeMap<String, String>) {
        let stills = stills.iter().collect::<Vec<_>>();
        for chunk in stills.chunks(4) {
            std::thread::scope(|scope| {
                for (number, image) in chunk {
                    scope.spawn(move || {
                        let result = self.hydrate_image(image, 960).and_then(|url| match url {
                            Some(url) => self.save_presentation(
                                poster, serde_json::json!({"episodes": {number.as_str(): url}})),
                            None => Ok(()),
                        });
                        if let Err(error) = result {
                            tracing::warn!(episode = %number, %error, "episode still hydration deferred");
                        }
                    });
                }
            });
        }
    }

    pub fn save_presentation(&self, poster: &str, updates: serde_json::Value) -> Result<()> {
        let _guard = self.presentation_lock.lock().unwrap();
        let Some(key) = cache_key(poster) else { return Ok(()); };
        let directory = self.root.join(key);
        fs::create_dir_all(&directory)?;
        let path = directory.join("presentation.json");
        let mut current: serde_json::Value = fs::read(&path).ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_else(|| serde_json::json!({}));
        if let Some(updates) = updates.as_object() {
            for (name, value) in updates {
                if name == "episodes" {
                    if !current[name].is_object() { current[name] = serde_json::json!({}); }
                    if let Some(episodes) = value.as_object() {
                        for (number, image) in episodes { current[name][number] = image.clone(); }
                    }
                } else { current[name] = value.clone(); }
            }
        }
        let temporary = directory.join(format!(".{}.json", uuid::Uuid::now_v7()));
        fs::write(&temporary, serde_json::to_vec(&current)?)?;
        fs::rename(&temporary, path)?;
        Ok(())
    }

    /// All title logos use the same language, identity and decoded-pixel checks.
    /// Missing or rejected candidates deliberately clear a previous selection.
    pub fn hydrate_title_logo(&self, artworks: &[ProviderArtwork], language: &str, kind: &str, id: i32, title: &str) -> serde_json::Value {
        let mut result = serde_json::json!({"logoUrl": null, "logoSelection": null});
        for artwork in super::logo::candidates(artworks, language, kind, id).into_iter().take(8) {
            match self.hydrate_logo(&artwork.url) {
                Ok((url, quality)) => {
                    result["logoUrl"] = serde_json::json!(url);
                    result["logoSelection"] = serde_json::json!({
                        "version": super::logo::VALIDATION_VERSION, "language": artwork.language,
                        "title": title, "mediaKind": kind, "tvdbId": id,
                        "sourceUrl": artwork.url, "quality": quality,
                    });
                    break;
                }
                Err(error) => tracing::debug!(tvdb_id = id, %error, "wordmark candidate rejected; checking next candidate"),
            }
        }
        result
    }

    fn hydrate_logo(&self, url: &str) -> Result<(String, super::logo::LogoQuality)> {
        let key = format!("{:x}", Sha256::digest(format!("logo-webp-v2:800:{url}").as_bytes()));
        let directory = self.root.join(&key);
        let marker = directory.join("logo-quality.json");
        let cached = || -> Option<super::logo::LogoQuality> {
            let quality: super::logo::LogoQuality = serde_json::from_slice(&fs::read(&marker).ok()?).ok()?;
            (quality.version == super::logo::VALIDATION_VERSION && directory.join("image.webp").is_file()).then_some(quality)
        };
        if let Some(quality) = cached() {
            return Ok((format!("{CACHE_ROUTE}{key}/image.webp"), quality));
        }
        fs::create_dir_all(&self.root)?;
        let temporary = self.root.join(format!(".{}", uuid::Uuid::now_v7()));
        fs::create_dir(&temporary)?;
        let outcome = (|| {
            let quality = self.encode_checked(url, &temporary, "image", 800, true)?.context("logo validation missing")?;
            fs::write(temporary.join("logo-quality.json"), serde_json::to_vec(&quality)?)?;
            match fs::rename(&temporary, &directory) {
                Ok(()) => Ok((format!("{CACHE_ROUTE}{key}/image.webp"), quality)),
                Err(_) if cached().is_some() => Ok((format!("{CACHE_ROUTE}{key}/image.webp"), cached().unwrap())),
                Err(error) => Err(error.into()),
            }
        })();
        if temporary.is_dir() { let _ = fs::remove_dir_all(&temporary); }
        outcome
    }

    fn encode(&self, url: &str, directory: &Path, name: &str, width: u32) -> Result<()> {
        self.encode_checked(url, directory, name, width, false).map(|_| ())
    }

    fn encode_checked(&self, url: &str, directory: &Path, name: &str, width: u32, logo: bool) -> Result<Option<super::logo::LogoQuality>> {
        self.encode_bytes(self.download(url)?, directory, name, width, logo)
    }

    /// Downloads a picture from one of the metadata sources.
    pub fn download(&self, url: &str) -> Result<Vec<u8>> {
        let parsed = reqwest::Url::parse(url)?;
        // Provider URLs are untrusted data. Do not turn hydration into an arbitrary URL proxy.
        let known_host = parsed.scheme() == "https"
            && matches!(
                parsed.host_str(),
                Some("image.tmdb.org" | "artworks.thetvdb.com" | "www.thetvdb.com")
            );
        if !known_host
            && self.image_mirror.as_deref() != Some(parsed.origin().ascii_serialization().as_str())
        {
            bail!("unsupported metadata artwork origin");
        }
        let _pass = self.downloads.enter();
        let response = self.http.get(parsed).send()?.error_for_status()?;
        if response
            .content_length()
            .is_some_and(|size| size > MAX_IMAGE_BYTES)
        {
            bail!("metadata artwork exceeds size limit");
        }
        let mut bytes = Vec::new();
        response.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_IMAGE_BYTES {
            bail!("metadata artwork exceeds size limit");
        }
        Ok(bytes)
    }

    fn encode_bytes(&self, bytes: Vec<u8>, directory: &Path, name: &str, width: u32, logo: bool) -> Result<Option<super::logo::LogoQuality>> {
        let input = directory.join(format!("{name}.input"));
        let output = directory.join(format!("{name}.webp"));
        fs::write(&input, bytes)?;
        let encoder = self.ffmpeg.as_ref().context("artwork encoder is not configured")?;
        let pam = directory.join("logo.pam");
        let quality = if logo {
            let mut decode = Command::new(encoder);
            decode.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
                .arg(&input).args(["-frames:v", "1", "-vf", "scale=w='min(1600,iw)':h='min(800,ih)':force_original_aspect_ratio=decrease", "-pix_fmt", "rgba", "-c:v", "pam", "-threads", "1"])
                .arg(&pam);
            run_encoder(&mut decode)?;
            Some(super::logo::inspect_pam(&fs::read(&pam)?)?)
        } else { None };
        let filter = quality.as_ref().map_or_else(|| format!("scale='min({width},iw)':-2"), |quality| {
            format!("crop={}:{}:{}:{},scale='min({width},iw)':-2", quality.width, quality.height, quality.x, quality.y)
        });
        let mut command = Command::new(self.ffmpeg.as_ref().context("artwork encoder is not configured")?);
        command
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
            .arg(if logo { &pam } else { &input })
            .args(["-frames:v", "1", "-vf"])
            .arg(filter)
            .args(["-c:v", "libwebp", "-quality", "82", "-threads", "1"])
            .arg(&output);
        run_encoder(&mut command)?;
        fs::remove_file(input)?;
        if logo { fs::remove_file(pam)?; }
        Ok(quality)
    }

    /// Replaces one picture and keeps the title's other picture, logo, episode stills
    /// and details. Returns the poster address of the new bundle.
    pub fn customize(&self, current: Option<&str>, variant: ArtworkVariant, image: Vec<u8>) -> Result<String> {
        if image.len() as u64 > MAX_IMAGE_BYTES {
            bail!("The picture is larger than 20 MB.");
        }
        if raster_image_type(&image).is_none() {
            bail!("Use a JPEG, PNG or WebP picture.");
        }
        let current = current.and_then(cache_key);
        let mut custom = current.map(|key| self.custom_artwork(key)).unwrap_or_default();
        custom.set(variant, format!("{:x}", Sha256::digest(&image)));
        self.build_custom(&custom, current, current, Some((variant, image)))
    }

    /// Moves the chosen pictures of `custom` onto a refreshed bundle. Returns the new
    /// poster address, or None when `custom` has no chosen pictures.
    pub fn rebase_custom(&self, custom: &str, fresh: &str) -> Result<Option<String>> {
        let (Some(custom_key), Some(fresh_key)) = (cache_key(custom), cache_key(fresh)) else {
            return Ok(None);
        };
        let artwork = self.custom_artwork(custom_key);
        if artwork == CustomArtwork::default() || custom_key == fresh_key {
            return Ok(None);
        }
        self.build_custom(&artwork, Some(custom_key), Some(fresh_key), None).map(Some)
    }

    fn custom_artwork(&self, key: &str) -> CustomArtwork {
        fs::read(self.root.join(key).join("custom.json")).ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn build_custom(
        &self,
        custom: &CustomArtwork,
        chosen_from: Option<&str>,
        base: Option<&str>,
        replacement: Option<(ArtworkVariant, Vec<u8>)>,
    ) -> Result<String> {
        let mut replacement = replacement;
        fs::create_dir_all(&self.root)?;
        let temporary = self.root.join(format!(".{}", uuid::Uuid::now_v7()));
        fs::create_dir(&temporary)?;
        let outcome = (|| {
            for variant in ArtworkVariant::ALL {
                if let Some((_, image)) = replacement.take_if(|(replaced, _)| *replaced == variant) {
                    self.encode_bytes(image, &temporary, variant.as_str(), variant.width(), false)
                        .context("The picture could not be read. Try another file.")?;
                    continue;
                }
                let source = if custom.digest(variant).is_some() { chosen_from } else { base };
                let source = source.map(|key| self.root.join(key).join(variant.file_name()));
                if let Some(source) = source.filter(|path| path.is_file()) {
                    fs::copy(source, temporary.join(variant.file_name()))?;
                }
            }
            // The address changes with any visible picture, because clients keep pictures forever.
            let mut identity = Sha256::new();
            identity.update(b"custom-webp-v1");
            for variant in ArtworkVariant::ALL {
                let bytes = fs::read(temporary.join(variant.file_name())).unwrap_or_default();
                identity.update((bytes.len() as u64).to_le_bytes());
                identity.update(&bytes);
            }
            let key = format!("{:x}", identity.finalize());
            let poster = format!("{CACHE_ROUTE}{key}/poster.webp");
            let directory = self.root.join(&key);
            fs::write(temporary.join("custom.json"), serde_json::to_vec(custom)?)?;
            fs::write(
                temporary.join("complete.json"),
                serde_json::to_vec(&serde_json::json!({
                    "format": "webp", "version": 1,
                    "hasBackground": temporary.join("background.webp").is_file(),
                }))?,
            )?;
            if !directory.join("complete.json").is_file() {
                match fs::rename(&temporary, &directory) {
                    Ok(()) => {}
                    Err(_) if directory.join("complete.json").is_file() => {}
                    Err(error) => return Err(error.into()),
                }
            }
            for key in [chosen_from, base].into_iter().flatten() {
                let details = fs::read(self.root.join(key).join("presentation.json")).ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok());
                if let Some(details) = details {
                    self.save_presentation(&poster, details)?;
                }
            }
            Ok(poster)
        })();
        if temporary.is_dir() { let _ = fs::remove_dir_all(&temporary); }
        outcome
    }

    pub fn asset_path(config: &AppConfig, key: &str, variant: &str) -> Option<PathBuf> {
        if key.len() != 64
            || !key.bytes().all(|byte| byte.is_ascii_hexdigit())
            || !matches!(variant, "poster.webp" | "background.webp" | "image.webp")
        {
            return None;
        }
        Some(Self::root(config).join(key).join(variant))
    }
}

pub(super) fn run_encoder(command: &mut Command) -> Result<()> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let _pass = ENCODERS.enter();
    let mut child = command.spawn().context("could not start artwork encoder")?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() { bail!("artwork encoding failed"); }
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(30) {
            let _ = child.kill(); let _ = child.wait();
            bail!("artwork encoding timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The type of an uploaded picture, from its content. SVG is refused because it can
/// carry scripts.
pub fn raster_image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn select_background(artworks: &[ProviderArtwork], series: bool) -> Option<&ProviderArtwork> {
    let preferred_host = if series { "artworks.thetvdb.com" } else { "image.tmdb.org" };
    let backgrounds = || artworks.iter().filter(|art| art.kind == "background" && !art.url.is_empty());
    // Artwork ordering is the provider's ranking. Banners/posters never become landscape images.
    backgrounds().find(|art| reqwest::Url::parse(&art.url).ok().is_some_and(|url| url.host_str() == Some(preferred_host)))
        .or_else(|| backgrounds().next())
}

fn cache_key(url: &str) -> Option<&str> {
    let (key, variant) = url.strip_prefix(CACHE_ROUTE)?.split_once('/')?;
    (key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()) && variant == "poster.webp").then_some(key)
}

pub fn presentation(config: &AppConfig, poster: Option<&str>) -> serde_json::Value {
    let mut value: serde_json::Value = poster.and_then(cache_key).and_then(|key| fs::read(ArtworkCache::root(config).join(key).join("presentation.json")).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_else(|| serde_json::json!({}));
    if !value.is_object() { return serde_json::json!({}); }
    if value["logoSelection"]["version"].as_u64() != Some(u64::from(super::logo::VALIDATION_VERSION))
        || !super::logo::language_matches(value["logoSelection"]["language"].as_str().unwrap_or_default(), &config.smg_default_language) {
        value["logoUrl"] = serde_json::Value::Null;
    }
    value
}

pub fn background_url(poster: Option<&str>) -> Option<String> {
    let poster = poster?;
    if poster.starts_with("/artwork/local/source/") {
        return Some(poster.to_owned());
    }
    poster
        .starts_with(CACHE_ROUTE)
        .then(|| poster.replace("/poster.webp", "/background.webp"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_paths_cannot_escape_and_landscape_is_separate() {
        let config = AppConfig::default();
        assert!(ArtworkCache::asset_path(&config, "../secret", "poster.webp").is_none());
        assert!(ArtworkCache::asset_path(&config, &"a".repeat(64), "../secret").is_none());
        assert_eq!(
            background_url(Some("/artwork/cache/id/poster.webp")),
            Some("/artwork/cache/id/background.webp".into())
        );
        assert_eq!(background_url(Some("https://example.com/poster.jpg")), None);
    }
}

#[cfg(test)]
mod custom_artwork_tests {
    use super::*;

    fn bundle(cache: &ArtworkCache, letter: &str, poster: &str, background: &str) -> String {
        let directory = cache.root.join(letter.repeat(64));
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("poster.webp"), poster).unwrap();
        fs::write(directory.join("background.webp"), background).unwrap();
        fs::write(directory.join("complete.json"), "{}").unwrap();
        format!("{CACHE_ROUTE}{}/poster.webp", letter.repeat(64))
    }

    fn read(cache: &ArtworkCache, poster: &str, file: &str) -> String {
        let key = cache_key(poster).unwrap();
        fs::read_to_string(cache.root.join(key).join(file)).unwrap()
    }

    #[test]
    fn a_refresh_keeps_the_chosen_poster_and_updates_everything_else() {
        let temp = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: temp.path().join("volt.sqlite3"),
            ..Default::default()
        };
        let cache = ArtworkCache::new(&config).unwrap();
        let chosen = bundle(&cache, "a", "chosen poster", "old background");
        let custom = CustomArtwork { poster: Some("digest".into()), background: None };
        fs::write(cache.root.join("a".repeat(64)).join("custom.json"), serde_json::to_vec(&custom).unwrap()).unwrap();
        cache.save_presentation(&chosen, serde_json::json!({"year": 1999, "episodes": {"1:1": "/one"}})).unwrap();
        let fresh = bundle(&cache, "b", "provider poster", "new background");
        cache.save_presentation(&fresh, serde_json::json!({"year": 2000, "episodes": {"1:2": "/two"}})).unwrap();

        let rebased = cache.rebase_custom(&chosen, &fresh).unwrap().unwrap();
        assert_eq!(read(&cache, &rebased, "poster.webp"), "chosen poster");
        assert_eq!(read(&cache, &rebased, "background.webp"), "new background");
        let details = presentation(&config, Some(&rebased));
        assert_eq!(details["year"], 2000);
        assert_eq!(details["episodes"]["1:1"], "/one");
        assert_eq!(details["episodes"]["1:2"], "/two");
        // The next refresh finds nothing new and keeps the same address.
        assert_eq!(cache.rebase_custom(&rebased, &fresh).unwrap().as_deref(), Some(rebased.as_str()));
        // A bundle nobody edited is simply replaced.
        assert_eq!(cache.rebase_custom(&fresh, &chosen).unwrap(), None);
    }

    #[test]
    fn uploads_must_be_raster_pictures() {
        let temp = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: temp.path().join("volt.sqlite3"),
            ..Default::default()
        };
        let cache = ArtworkCache::new(&config).unwrap();
        let error = cache.customize(None, ArtworkVariant::Poster, b"<svg/>".to_vec()).unwrap_err();
        assert!(error.to_string().contains("JPEG, PNG or WebP"));
    }

    #[test]
    fn pictures_are_only_downloaded_from_metadata_sources() {
        let config = AppConfig {
            tmdb_image_base_url: Some("http://127.0.0.1:1/images".into()),
            ..Default::default()
        };
        let cache = ArtworkCache::new(&config).unwrap();
        let refused = |url: &str| cache.download(url).unwrap_err().to_string().contains("unsupported");
        assert!(refused("http://image.tmdb.org/a.jpg"));
        assert!(refused("https://example.com/a.jpg"));
        assert!(refused("http://127.0.0.1:2/a.jpg"));
        assert!(!refused("http://127.0.0.1:1/images/a.jpg"));
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    #[test]
    fn landscape_selection_prefers_tvdb_series_and_tmdb_movies() {
        let artwork = vec![
            ProviderArtwork { kind: "poster".into(), url: "https://artworks.thetvdb.com/poster.jpg".into(), ..Default::default() },
            ProviderArtwork { kind: "background".into(), url: "https://image.tmdb.org/t/p/original/movie.jpg".into(), ..Default::default() },
            ProviderArtwork { kind: "background".into(), url: "https://artworks.thetvdb.com/background.jpg".into(), ..Default::default() },
        ];
        assert_eq!(select_background(&artwork, true).unwrap().url, artwork[2].url);
        assert_eq!(select_background(&artwork, false).unwrap().url, artwork[1].url);
        assert!(select_background(&artwork[..1], true).is_none());
    }
    #[test]
    fn presentation_merges_episode_stills_without_losing_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        let cache = ArtworkCache::new(&config).unwrap();
        let url = format!("{CACHE_ROUTE}{}/poster.webp", "a".repeat(64));
        cache.save_presentation(&url, serde_json::json!({"year":2026,"episodes":{"1:1":"/one.webp"}})).unwrap();
        cache.save_presentation(&url, serde_json::json!({"episodes":{"1:2":"/two.webp"}})).unwrap();
        let saved = presentation(&config, Some(&url));
        assert_eq!(saved["year"], 2026);
        assert_eq!(saved["episodes"]["1:1"], "/one.webp");
        assert_eq!(saved["episodes"]["1:2"], "/two.webp");
        assert!(cache_key("/artwork/cache/../poster.webp").is_none());
    }

    #[test]
    fn old_or_wrong_language_selections_fall_back_and_refresh_clears_stale_logo() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        config.smg_default_language = "eng".into();
        let cache = ArtworkCache::new(&config).unwrap();
        let poster = format!("{CACHE_ROUTE}{}/poster.webp", "b".repeat(64));
        cache.save_presentation(&poster, serde_json::json!({"year":2013,"logoUrl":"/old.webp","episodes":{"1:1":"/still.webp"}})).unwrap();
        assert!(presentation(&config, Some(&poster))["logoUrl"].is_null());
        cache.save_presentation(&poster, serde_json::json!({"logoSelection":{"version":2,"language":"por"}})).unwrap();
        assert!(presentation(&config, Some(&poster))["logoUrl"].is_null());
        let updates = cache.hydrate_title_logo(&[], "eng", "movie", 830, "We're the Millers");
        cache.save_presentation(&poster, updates).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(temp.path().join("artwork").join("b".repeat(64)).join("presentation.json")).unwrap()).unwrap();
        assert!(saved["logoUrl"].is_null());
        assert!(saved["logoSelection"].is_null());
        assert_eq!(saved["episodes"]["1:1"], "/still.webp");
    }
}
