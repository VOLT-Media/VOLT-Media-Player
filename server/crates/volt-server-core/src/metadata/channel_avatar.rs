//! Channel pictures for downloaded YouTube videos.
//!
//! The picture comes from the channel's own YouTube page (its `og:image`).
//! The channel is found from the video's yt-dlp sidecar (`channel_url` or
//! `channel_id`) and, when the download kept no channel link, by searching
//! YouTube for a channel with the same name. Pictures are cached on disk, and
//! a failed lookup is remembered for a few days so browsing never hammers
//! YouTube.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use volt_model::library::MediaSourceSummary;

use super::local_video::LocalVideoMetadata;
use crate::config::AppConfig;

const RETRY_MISSES_AFTER: Duration = Duration::from_secs(3 * 24 * 60 * 60);
const MAX_PAGE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 2 * 1024 * 1024;
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

/// A cached channel picture and its MIME type.
pub struct ChannelAvatar {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

/// Where a channel can be looked up, from the video's download info.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelLookup {
    pub name: String,
    pub page_url: Option<String>,
}

impl ChannelLookup {
    fn cache_key(&self) -> String {
        format!("{:x}", Sha256::digest(self.name.to_lowercase().as_bytes()))
    }
}

/// The channel of a downloaded video, or None when it has no channel name.
pub fn lookup_for_source(config: &AppConfig, source: &MediaSourceSummary) -> Option<ChannelLookup> {
    let info = LocalVideoMetadata::new(config).download_info(&source.path);
    let name = info.channel.clone()?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let page_url = info
        .channel_url
        .as_deref()
        .and_then(youtube_page_url)
        .or_else(|| {
            info.channel_id
                .as_deref()
                .filter(|id| valid_channel_id(id))
                .map(|id| format!("https://www.youtube.com/channel/{id}"))
        })
        .or_else(|| info.uploader_url.as_deref().and_then(youtube_page_url));
    Some(ChannelLookup { name, page_url })
}

/// Returns the channel's picture, fetching and caching it on first use.
pub fn channel_avatar(config: &AppConfig, lookup: &ChannelLookup) -> Result<Option<ChannelAvatar>> {
    let root = avatar_root(config);
    let key = lookup.cache_key();
    let image = root.join(format!("{key}.img"));
    if let Some(avatar) = read_cached(&image) {
        return Ok(Some(avatar));
    }
    let miss = root.join(format!("{key}.miss"));
    if recently_missed(&miss) {
        return Ok(None);
    }
    fs::create_dir_all(&root).context("create channel picture cache")?;
    match fetch_avatar(lookup) {
        Ok(bytes) => {
            let temp = root.join(format!("{key}.tmp"));
            fs::write(&temp, &bytes)?;
            fs::rename(&temp, &image)?;
            let _ = fs::remove_file(&miss);
            Ok(read_cached(&image))
        }
        Err(error) => {
            tracing::info!(channel = %lookup.name, %error, "channel picture not found");
            let _ = fs::write(&miss, b"");
            Ok(None)
        }
    }
}

fn avatar_root(config: &AppConfig) -> PathBuf {
    config
        .database_path
        .parent()
        .unwrap_or(Path::new("data"))
        .join("channel-avatars")
}

fn read_cached(path: &Path) -> Option<ChannelAvatar> {
    let bytes = fs::read(path).ok()?;
    let content_type = image_type(&bytes)?;
    Some(ChannelAvatar {
        bytes,
        content_type,
    })
}

fn recently_missed(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age < RETRY_MISSES_AFTER)
}

fn fetch_avatar(lookup: &ChannelLookup) -> Result<Vec<u8>> {
    let client = Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(USER_AGENT)
        .build()?;
    let page_url = match &lookup.page_url {
        Some(url) => url.clone(),
        None => {
            let search = reqwest::Url::parse_with_params(
                "https://www.youtube.com/results",
                // `sp` limits results to channels.
                &[("search_query", lookup.name.as_str()), ("sp", "EgIQAg==")],
            )?;
            let html = get_text(&client, search.as_str())?;
            let id = channel_id_from_search(&html, &lookup.name)
                .context("no channel in search results")?;
            format!("https://www.youtube.com/channel/{id}")
        }
    };
    let html = get_text(&client, &page_url)?;
    let image_url = avatar_url_from_channel_page(&html).context("channel page has no picture")?;
    get_image(&client, &image_url)
}

fn request(client: &Client, url: &str) -> reqwest::blocking::RequestBuilder {
    client
        .get(url)
        .header(reqwest::header::ACCEPT_LANGUAGE, "en")
        // Skips the EU cookie consent page, which has no channel data.
        .header(reqwest::header::COOKIE, "SOCS=CAI; CONSENT=YES+1")
}

fn get_text(client: &Client, url: &str) -> Result<String> {
    let response = request(client, url).send()?.error_for_status()?;
    let mut body = Vec::new();
    response.take(MAX_PAGE_BYTES).read_to_end(&mut body)?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn get_image(client: &Client, url: &str) -> Result<Vec<u8>> {
    let response = request(client, url).send()?.error_for_status()?;
    let mut bytes = Vec::new();
    response.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES || image_type(&bytes).is_none() {
        bail!("channel picture is not an image");
    }
    Ok(bytes)
}

/// Only YouTube channel pages are fetched.
fn youtube_page_url(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?;
    (parsed.scheme() == "https"
        && matches!(host, "www.youtube.com" | "youtube.com" | "m.youtube.com"))
    .then(|| format!("https://www.youtube.com{}", parsed.path()))
}

fn valid_channel_id(id: &str) -> bool {
    id.len() == 24
        && id.starts_with("UC")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Picture hosts YouTube uses for channel avatars.
fn allowed_image_url(url: &str) -> Option<String> {
    let url = if url.starts_with("//") {
        format!("https:{url}")
    } else {
        url.to_string()
    };
    let parsed = reqwest::Url::parse(&url).ok()?;
    let host = parsed.host_str()?;
    (parsed.scheme() == "https"
        && (host.ends_with(".ggpht.com") || host.ends_with(".googleusercontent.com")))
    .then_some(url)
}

/// The first channel result whose name matches, else the first channel result.
fn channel_id_from_search(html: &str, name: &str) -> Option<String> {
    let marker = "\"channelRenderer\":{\"channelId\":\"";
    let wanted = normalize(name);
    let mut first = None;
    let mut rest = html;
    while let Some(start) = rest.find(marker) {
        rest = &rest[start + marker.len()..];
        let id = rest.split('"').next()?;
        if !valid_channel_id(id) {
            continue;
        }
        let title = rest
            .find("\"title\":{\"simpleText\":\"")
            .filter(|at| *at < 400)
            .map(|at| &rest[at + 23..])
            .and_then(|tail| tail.split('"').next())
            .map(unescape_json);
        if title.as_deref().map(normalize).as_deref() == Some(wanted.as_str()) {
            return Some(id.to_string());
        }
        first.get_or_insert_with(|| id.to_string());
    }
    first
}

fn avatar_url_from_channel_page(html: &str) -> Option<String> {
    let meta = html
        .find("<meta property=\"og:image\" content=\"")
        .and_then(|at| {
            let tail = &html[at + 35..];
            tail.split('"').next().map(|url| url.replace("&amp;", "&"))
        });
    meta.and_then(|url| allowed_image_url(&url)).or_else(|| {
        let at = html.find("\"avatar\":{\"thumbnails\":[{\"url\":\"")?;
        let url = html[at + 32..].split('"').next()?;
        allowed_image_url(&unescape_json(url))
    })
}

fn unescape_json(value: &str) -> String {
    value
        .replace("\\u0026", "&")
        .replace("\\/", "/")
        .replace("\\\"", "\"")
}

fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_prefers_the_channel_with_the_same_name() {
        let html = r#"..."channelRenderer":{"channelId":"UCaaaaaaaaaaaaaaaaaaaaaa","title":{"simpleText":"Simon Wilson Fans"},"x":1}..."channelRenderer":{"channelId":"UCbbbbbbbbbbbbbbbbbbbbbb","title":{"simpleText":"Simon Wilson"},"y":2}"#;
        assert_eq!(
            channel_id_from_search(html, "simon wilson").as_deref(),
            Some("UCbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert_eq!(
            channel_id_from_search(html, "Someone Else").as_deref(),
            Some("UCaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(channel_id_from_search("no results", "x"), None);
    }

    #[test]
    fn channel_page_picture_comes_only_from_youtube_image_hosts() {
        let page = r#"<meta property="og:image" content="https://yt3.googleusercontent.com/abc=s900-c-k-c0x00ffffff-no-rj">"#;
        assert_eq!(
            avatar_url_from_channel_page(page).as_deref(),
            Some("https://yt3.googleusercontent.com/abc=s900-c-k-c0x00ffffff-no-rj")
        );
        let fallback = r#"<meta property="og:image" content="https://evil.example/x.png">"avatar":{"thumbnails":[{"url":"https://yt3.ggpht.com/def=s88"}]}"#;
        assert_eq!(
            avatar_url_from_channel_page(fallback).as_deref(),
            Some("https://yt3.ggpht.com/def=s88")
        );
        assert_eq!(
            avatar_url_from_channel_page(
                r#"<meta property="og:image" content="http://127.0.0.1/x">"#
            ),
            None
        );
    }

    #[test]
    fn only_youtube_channel_links_are_followed() {
        assert_eq!(
            youtube_page_url("https://www.youtube.com/@SimonWilson").as_deref(),
            Some("https://www.youtube.com/@SimonWilson")
        );
        assert_eq!(
            youtube_page_url("https://youtube.com/channel/UCbbbbbbbbbbbbbbbbbbbbbb?x=1").as_deref(),
            Some("https://www.youtube.com/channel/UCbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert_eq!(youtube_page_url("https://example.com/@x"), None);
        assert_eq!(youtube_page_url("http://www.youtube.com/@x"), None);
        assert!(valid_channel_id("UCbbbbbbbbbbbbbbbbbbbbbb"));
        assert!(!valid_channel_id("UC../../etc"));
    }

    #[test]
    fn cache_misses_and_recognises_image_types() {
        assert_eq!(image_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(image_type(b"<html>"), None);
        let dir = std::env::temp_dir().join(format!("volt-avatar-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let miss = dir.join("x.miss");
        assert!(!recently_missed(&miss));
        fs::write(&miss, b"").unwrap();
        assert!(recently_missed(&miss));
        let _ = fs::remove_dir_all(dir);
    }
}
