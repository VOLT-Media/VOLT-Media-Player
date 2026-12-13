//! Remote subtitle search and download through OpenSubtitles.com (REST API v1).
//!
//! Enabled when `VOLT_OPENSUBTITLES_API_KEY` is set. Optional
//! `VOLT_OPENSUBTITLES_USERNAME` / `VOLT_OPENSUBTITLES_PASSWORD` sign in for the
//! account's (higher) download quota; without them OpenSubtitles allows a few
//! anonymous downloads per day.
//!
//! Searches use the file's OpenSubtitles hash first (exact match for that
//! release) and then IMDb / TMDB ids or the title, with season and episode
//! numbers for episodes.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::json;

pub const PROVIDER_NAME: &str = "Open Subtitles";
const API_BASE: &str = "https://api.opensubtitles.com/api/v1";
const USER_AGENT: &str = concat!("Volt v", env!("CARGO_PKG_VERSION"));
const MAX_SUBTITLE_BYTES: u64 = 10 * 1024 * 1024;
const ID_PREFIX: &str = "opensubtitles";

#[derive(Debug, Clone)]
pub struct OpenSubtitlesConfig {
    pub api_key: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl OpenSubtitlesConfig {
    pub fn from_env() -> Option<Self> {
        let value = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        Some(Self {
            api_key: value("VOLT_OPENSUBTITLES_API_KEY")?,
            username: value("VOLT_OPENSUBTITLES_USERNAME"),
            password: value("VOLT_OPENSUBTITLES_PASSWORD"),
        })
    }
}

/// What we know about the video to search for.
#[derive(Debug, Clone, Default)]
pub struct SubtitleQuery {
    pub language: String,
    pub file_path: Option<String>,
    pub title: String,
    pub year: Option<u16>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub is_episode: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSubtitle {
    pub id: String,
    pub name: String,
    pub language_iso3: String,
    pub format: String,
    pub author: Option<String>,
    pub comment: Option<String>,
    pub date_created: Option<String>,
    pub community_rating: Option<f32>,
    pub frame_rate: Option<f32>,
    pub download_count: Option<u64>,
    pub is_hash_match: bool,
    pub ai_translated: bool,
    pub machine_translated: bool,
    pub forced: bool,
    pub hearing_impaired: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DownloadedSubtitle {
    pub language_iso3: String,
    pub format: String,
    pub forced: bool,
    pub hearing_impaired: bool,
    pub bytes: Vec<u8>,
}

/// The parts of a subtitle id; the id carries what the download needs so no
/// search state has to be kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSubtitleId {
    pub file_id: u64,
    pub language_iso3: String,
    pub format: String,
    pub forced: bool,
    pub hearing_impaired: bool,
}

impl RemoteSubtitleId {
    pub fn encode(&self) -> String {
        let flags = format!(
            "{}{}",
            if self.forced { "f" } else { "" },
            if self.hearing_impaired { "h" } else { "" }
        );
        format!(
            "{ID_PREFIX}_{}_{}_{}_{}",
            self.language_iso3,
            self.format,
            if flags.is_empty() { "-" } else { &flags },
            self.file_id
        )
    }

    pub fn parse(id: &str) -> Option<Self> {
        let mut parts = id.trim().split('_');
        if parts.next()? != ID_PREFIX {
            return None;
        }
        let language_iso3 = parts.next()?.to_string();
        let format = parts.next()?.to_string();
        let flags = parts.next()?;
        let file_id = parts.next()?.parse().ok()?;
        if parts.next().is_some()
            || !language_iso3.chars().all(|c| c.is_ascii_alphabetic())
            || !matches!(format.as_str(), "srt" | "vtt" | "ass" | "ssa")
        {
            return None;
        }
        Some(Self {
            file_id,
            language_iso3,
            format,
            forced: flags.contains('f'),
            hearing_impaired: flags.contains('h'),
        })
    }
}

pub struct OpenSubtitlesClient {
    config: OpenSubtitlesConfig,
    http: reqwest::blocking::Client,
}

static LOGIN_TOKEN: Mutex<Option<(String, Instant)>> = Mutex::new(None);

impl OpenSubtitlesClient {
    pub fn new(config: OpenSubtitlesConfig) -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .https_only(true)
            .redirect(reqwest::redirect::Policy::limited(3))
            .user_agent(USER_AGENT)
            .build()?;
        Ok(Self { config, http })
    }

    pub fn search(&self, query: &SubtitleQuery) -> Result<Vec<RemoteSubtitle>> {
        let language_iso3 = query.language.trim().to_ascii_lowercase();
        let language = iso3_to_opensubtitles(&language_iso3)
            .ok_or_else(|| anyhow!("unsupported subtitle language '{language_iso3}'"))?;
        let mut params: Vec<(&str, String)> = vec![("languages", language.to_string())];
        if let Some(hash) = query
            .file_path
            .as_deref()
            .and_then(|path| movie_hash(Path::new(path)).ok())
        {
            params.push(("moviehash", hash));
        }
        let imdb = query
            .imdb_id
            .as_deref()
            .map(|id| id.trim().trim_start_matches("tt").trim_start_matches('0'))
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()));
        let tmdb = query
            .tmdb_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()));
        match (query.is_episode, imdb, tmdb) {
            (true, Some(id), _) => params.push(("parent_imdb_id", id.to_string())),
            (true, None, Some(id)) => params.push(("parent_tmdb_id", id.to_string())),
            (false, Some(id), _) => params.push(("imdb_id", id.to_string())),
            (false, None, Some(id)) => params.push(("tmdb_id", id.to_string())),
            _ => {
                params.push(("query", query.title.trim().to_lowercase()));
                if let Some(year) = query.year {
                    params.push(("year", year.to_string()));
                }
            }
        }
        if query.is_episode {
            if let Some(season) = query.season_number {
                params.push(("season_number", season.to_string()));
            }
            if let Some(episode) = query.episode_number {
                params.push(("episode_number", episode.to_string()));
            }
        }
        // OpenSubtitles asks clients to send parameters sorted, to share cache.
        params.sort_by(|a, b| a.0.cmp(b.0));
        let response = self
            .http
            .get(format!("{API_BASE}/subtitles"))
            .header("Api-Key", &self.config.api_key)
            .query(&params)
            .send()
            .context("OpenSubtitles search request failed")?;
        let status = response.status();
        if !status.is_success() {
            bail!("OpenSubtitles search failed with HTTP {status}");
        }
        let body: SearchResponse = response.json().context("OpenSubtitles search response")?;
        Ok(map_search_results(body, &language_iso3))
    }

    pub fn download(&self, id: &RemoteSubtitleId) -> Result<DownloadedSubtitle> {
        let mut request = self
            .http
            .post(format!("{API_BASE}/download"))
            .header("Api-Key", &self.config.api_key)
            .json(&json!({ "file_id": id.file_id, "sub_format": id.format }));
        if let Some(token) = self.login_token()? {
            request = request.bearer_auth(token);
        }
        let response = request
            .send()
            .context("OpenSubtitles download request failed")?;
        let status = response.status();
        if status.as_u16() == 406 || status.as_u16() == 429 {
            bail!("OpenSubtitles download quota reached; try again later");
        }
        if !status.is_success() {
            bail!("OpenSubtitles download failed with HTTP {status}");
        }
        let link: DownloadResponse = response.json().context("OpenSubtitles download response")?;
        let file = self
            .http
            .get(&link.link)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .context("OpenSubtitles file download failed")?;
        let mut bytes = Vec::new();
        file.take(MAX_SUBTITLE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SUBTITLE_BYTES {
            bail!("subtitle file is too large");
        }
        Ok(DownloadedSubtitle {
            language_iso3: id.language_iso3.clone(),
            format: id.format.clone(),
            forced: id.forced,
            hearing_impaired: id.hearing_impaired,
            bytes,
        })
    }

    fn login_token(&self) -> Result<Option<String>> {
        let (Some(username), Some(password)) = (&self.config.username, &self.config.password)
        else {
            return Ok(None);
        };
        let mut cached = LOGIN_TOKEN
            .lock()
            .map_err(|_| anyhow!("token lock poisoned"))?;
        if let Some((token, at)) = cached.as_ref()
            && at.elapsed() < Duration::from_secs(12 * 60 * 60)
        {
            return Ok(Some(token.clone()));
        }
        let response = self
            .http
            .post(format!("{API_BASE}/login"))
            .header("Api-Key", &self.config.api_key)
            .json(&json!({ "username": username, "password": password }))
            .send()
            .context("OpenSubtitles login failed")?;
        if !response.status().is_success() {
            // Fall back to anonymous downloads rather than failing outright.
            tracing::warn!(status = %response.status(), "OpenSubtitles login was rejected");
            return Ok(None);
        }
        let login: LoginResponse = response.json()?;
        *cached = Some((login.token.clone(), Instant::now()));
        Ok(Some(login.token))
    }
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    data: Vec<SearchItem>,
}

#[derive(Debug, Deserialize)]
struct SearchItem {
    attributes: SearchAttributes,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SearchAttributes {
    language: Option<String>,
    download_count: Option<u64>,
    hearing_impaired: bool,
    foreign_parts_only: bool,
    fps: Option<f32>,
    ratings: Option<f32>,
    upload_date: Option<String>,
    ai_translated: bool,
    machine_translated: bool,
    release: Option<String>,
    comments: Option<String>,
    moviehash_match: bool,
    uploader: Option<Uploader>,
    files: Vec<SearchFile>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Uploader {
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SearchFile {
    file_id: u64,
    file_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DownloadResponse {
    link: String,
}

#[derive(Debug, Deserialize)]
struct LoginResponse {
    token: String,
}

fn map_search_results(body: SearchResponse, language_iso3: &str) -> Vec<RemoteSubtitle> {
    let mut results: Vec<RemoteSubtitle> = body
        .data
        .into_iter()
        .filter_map(|item| {
            let attributes = item.attributes;
            let file = attributes.files.into_iter().find(|file| file.file_id > 0)?;
            let id = RemoteSubtitleId {
                file_id: file.file_id,
                language_iso3: language_iso3.to_string(),
                format: "srt".to_string(),
                forced: attributes.foreign_parts_only,
                hearing_impaired: attributes.hearing_impaired,
            };
            let name = attributes
                .release
                .filter(|release| !release.trim().is_empty())
                .or(file.file_name)
                .unwrap_or_else(|| format!("Subtitle {}", file.file_id));
            let _ = attributes.language;
            Some(RemoteSubtitle {
                id: id.encode(),
                name,
                language_iso3: language_iso3.to_string(),
                format: "srt".to_string(),
                author: attributes.uploader.and_then(|uploader| uploader.name),
                comment: attributes
                    .comments
                    .filter(|comment| !comment.trim().is_empty()),
                date_created: attributes.upload_date,
                community_rating: attributes.ratings,
                frame_rate: attributes.fps.filter(|fps| *fps > 0.0),
                download_count: attributes.download_count,
                is_hash_match: attributes.moviehash_match,
                ai_translated: attributes.ai_translated,
                machine_translated: attributes.machine_translated,
                forced: attributes.foreign_parts_only,
                hearing_impaired: attributes.hearing_impaired,
            })
        })
        .collect();
    // Exact file matches first, then human translations, then popularity.
    results.sort_by(|a, b| {
        b.is_hash_match
            .cmp(&a.is_hash_match)
            .then(
                (a.ai_translated || a.machine_translated)
                    .cmp(&(b.ai_translated || b.machine_translated)),
            )
            .then(
                b.download_count
                    .unwrap_or(0)
                    .cmp(&a.download_count.unwrap_or(0)),
            )
    });
    results
}

/// The OpenSubtitles hash: file size plus the 64-bit little-endian word sums
/// of the first and last 64 KiB.
pub fn movie_hash(path: &Path) -> Result<String> {
    const CHUNK: u64 = 64 * 1024;
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size < CHUNK {
        bail!("file too small to hash");
    }
    let mut hash = size;
    let mut buffer = vec![0_u8; CHUNK as usize];
    for offset in [0, size - CHUNK] {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buffer)?;
        for word in buffer.chunks_exact(8) {
            hash = hash.wrapping_add(u64::from_le_bytes(word.try_into().expect("8 bytes")));
        }
    }
    Ok(format!("{hash:016x}"))
}

/// Jellyfin sends ISO 639-2 (three-letter) codes; OpenSubtitles wants its own
/// mostly ISO 639-1 codes.
pub fn iso3_to_opensubtitles(iso3: &str) -> Option<&'static str> {
    Some(match iso3 {
        "eng" => "en",
        "spa" => "es",
        "fre" | "fra" => "fr",
        "ger" | "deu" => "de",
        "ita" => "it",
        "por" => "pt-PT",
        "pob" => "pt-BR",
        "dut" | "nld" => "nl",
        "swe" => "sv",
        "nor" | "nob" | "nno" => "no",
        "dan" => "da",
        "fin" => "fi",
        "ice" | "isl" => "is",
        "pol" => "pl",
        "cze" | "ces" => "cs",
        "slo" | "slk" => "sk",
        "slv" => "sl",
        "hun" => "hu",
        "rum" | "ron" => "ro",
        "bul" => "bg",
        "hrv" => "hr",
        "srp" => "sr",
        "bos" => "bs",
        "mac" | "mkd" => "mk",
        "gre" | "ell" => "el",
        "tur" => "tr",
        "rus" => "ru",
        "ukr" => "uk",
        "bel" => "be",
        "est" => "et",
        "lav" => "lv",
        "lit" => "lt",
        "ara" => "ar",
        "heb" => "he",
        "per" | "fas" => "fa",
        "hin" => "hi",
        "ben" => "bn",
        "tam" => "ta",
        "tel" => "te",
        "mal" => "ml",
        "urd" => "ur",
        "tha" => "th",
        "vie" => "vi",
        "ind" => "id",
        "may" | "msa" => "ms",
        "tgl" | "fil" => "tl",
        "chi" | "zho" => "zh-CN",
        "zht" => "zh-TW",
        "jpn" => "ja",
        "kor" => "ko",
        "cat" => "ca",
        "baq" | "eus" => "eu",
        "glg" => "gl",
        "alb" | "sqi" => "sq",
        "arm" | "hye" => "hy",
        "geo" | "kat" => "ka",
        "afr" => "af",
        "swa" => "sw",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_ids_round_trip() {
        let id = RemoteSubtitleId {
            file_id: 1234567,
            language_iso3: "eng".into(),
            format: "srt".into(),
            forced: false,
            hearing_impaired: true,
        };
        assert_eq!(id.encode(), "opensubtitles_eng_srt_h_1234567");
        assert_eq!(RemoteSubtitleId::parse(&id.encode()), Some(id));
        assert_eq!(
            RemoteSubtitleId::parse("opensubtitles_eng_srt_-_9")
                .unwrap()
                .file_id,
            9
        );
        assert!(RemoteSubtitleId::parse("other_eng_srt_-_9").is_none());
        assert!(RemoteSubtitleId::parse("opensubtitles_eng_exe_-_9").is_none());
        assert!(RemoteSubtitleId::parse("opensubtitles_../_srt_-_9").is_none());
    }

    #[test]
    fn maps_jellyfin_languages() {
        assert_eq!(iso3_to_opensubtitles("eng"), Some("en"));
        assert_eq!(iso3_to_opensubtitles("ger"), Some("de"));
        assert_eq!(iso3_to_opensubtitles("pob"), Some("pt-BR"));
        assert_eq!(iso3_to_opensubtitles("xxx"), None);
    }

    #[test]
    fn movie_hash_matches_reference_algorithm() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("video.bin");
        // 128 KiB + 8 bytes of 0x01: every 64-bit word is 0x0101..01.
        let size = 128 * 1024 + 8;
        std::fs::write(&path, vec![1_u8; size]).unwrap();
        let word = u64::from_le_bytes([1; 8]);
        let expected = (size as u64).wrapping_add(word.wrapping_mul(2 * 8192));
        assert_eq!(movie_hash(&path).unwrap(), format!("{expected:016x}"));
    }

    #[test]
    fn search_results_prefer_exact_file_matches() {
        let body: SearchResponse = serde_json::from_value(json!({
            "data": [
                {"attributes": {"language": "en", "download_count": 900, "release": "Popular",
                    "files": [{"file_id": 1, "file_name": "a.srt"}]}},
                {"attributes": {"language": "en", "download_count": 5, "release": "Exact",
                    "moviehash_match": true, "hearing_impaired": true,
                    "uploader": {"name": "someone"}, "ratings": 8.5,
                    "files": [{"file_id": 2}]}},
                {"attributes": {"language": "en", "files": []}}
            ]
        }))
        .unwrap();
        let results = map_search_results(body, "eng");
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].name, "Exact");
        assert!(results[0].is_hash_match && results[0].hearing_impaired);
        assert_eq!(results[0].id, "opensubtitles_eng_srt_h_2");
        assert_eq!(results[0].author.as_deref(), Some("someone"));
        assert_eq!(results[1].name, "Popular");
    }
}
