//! Artwork is downloaded and encoded during hydration, never during a browse request.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::AppConfig;

pub const CACHE_ROUTE: &str = "/artwork/cache/";
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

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
    presentation_lock: std::sync::Arc<std::sync::Mutex<()>>,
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
        let parsed = reqwest::Url::parse(url)?;
        // Provider URLs are untrusted data. Do not turn hydration into an arbitrary URL proxy.
        if parsed.scheme() != "https"
            || !matches!(
                parsed.host_str(),
                Some("image.tmdb.org" | "artworks.thetvdb.com" | "www.thetvdb.com")
            )
        {
            bail!("unsupported metadata artwork origin");
        }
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
        std::thread::sleep(Duration::from_millis(50));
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
