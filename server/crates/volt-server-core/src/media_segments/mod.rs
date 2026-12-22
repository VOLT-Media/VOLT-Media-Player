//! Media segments (intro, credits, recap, ...) for skip buttons.
//!
//! Movies use chapter names only. Episodes are analysed a whole season at a
//! time in the background: chapter names first, otherwise audio shared with
//! neighbouring episodes (see [`detect`]). Results are stored per item and
//! re-analysed when the file changes.

pub mod detect;

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, bail};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{EpisodeId, MovieId, SeasonId};
use volt_model::library::{MediaSourceAvailability, MediaSourceTechnicalDetails};

use self::detect::{DetectedSegment, SegmentType};
use crate::library::persistence::StoreLibraryRepository;
use crate::library::record::MediaSourceRecord;
use crate::library::repository::LibraryRepository;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlRuntime, StoreDatastore};

const INTRO_WINDOW_MS: u64 = 10 * 60 * 1000;
const CREDITS_WINDOW_MS: u64 = 5 * 60 * 1000;
/// Credits that end this close to the analysed window's end run to the end.
const CREDITS_TAIL_SLACK_MS: u64 = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSegment {
    pub id: String,
    pub item_id: String,
    pub kind: SegmentType,
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Clone)]
pub struct MediaSegmentService {
    db: StoreDatastore,
    repo: StoreLibraryRepository,
    ffmpeg: Option<PathBuf>,
}

/// Seasons being analysed right now (one analysis per season at a time).
static RUNNING: OnceLock<Mutex<HashSet<SeasonId>>> = OnceLock::new();

fn running() -> &'static Mutex<HashSet<SeasonId>> {
    RUNNING.get_or_init(Default::default)
}

static ANALYSIS_DISABLED: OnceLock<bool> = OnceLock::new();

impl MediaSegmentService {
    pub fn new(db: StoreDatastore, repo: StoreLibraryRepository, ffmpeg: Option<PathBuf>) -> Self {
        Self { db, repo, ffmpeg }
    }

    /// Stored segments for a movie or episode id. Analyses the item (or starts
    /// its season's analysis in the background) when it has not been done yet.
    pub fn segments(&self, item_id: &str) -> Result<Vec<MediaSegment>> {
        let item_id = item_id.trim().to_string();
        if let Ok(movie_id) = item_id.parse::<MovieId>()
            && self.repo.get_movie(movie_id)?.is_some()
        {
            let sources = self.repo.list_media_sources_for_movie(movie_id)?;
            if let Some(source) = available(&sources) {
                let signature = signature(source);
                if self.analysis_signature(&item_id)?.as_deref() != Some(signature.as_str()) {
                    let details = technical_details(source);
                    let found = chapters_of(details.as_ref());
                    self.replace_segments(&item_id, &signature, &found, "chapters")?;
                }
            }
            return self.stored_segments(&item_id);
        }
        if let Ok(episode_id) = item_id.parse::<EpisodeId>()
            && let Some(episode) = self.repo.get_episode(episode_id)?
        {
            let sources = self.repo.list_media_sources_for_episode(episode_id)?;
            if let Some(source) = available(&sources)
                && self.analysis_signature(&item_id)?.as_deref() != Some(signature(source).as_str())
            {
                self.analyze_season_in_background(episode.series_id, episode.season_id);
            }
        }
        self.stored_segments(&item_id)
    }

    fn analyze_season_in_background(
        &self,
        series_id: volt_model::identity::ids::SeriesId,
        season_id: SeasonId,
    ) {
        if *ANALYSIS_DISABLED.get_or_init(|| {
            std::env::var("VOLT_MEDIA_SEGMENT_DETECTION")
                .is_ok_and(|value| matches!(value.trim(), "0" | "false" | "off"))
        }) {
            return;
        }
        {
            let Ok(mut running) = running().lock() else {
                return;
            };
            if !running.insert(season_id) {
                return;
            }
        }
        let service = self.clone();
        let spawned = std::thread::Builder::new()
            .name("volt-media-segments".into())
            .spawn(move || {
                if let Err(error) = service.analyze_season(series_id, season_id) {
                    tracing::warn!(%error, %season_id, "media segment analysis failed");
                }
                if let Ok(mut running) = running().lock() {
                    running.remove(&season_id);
                }
            });
        if spawned.is_err()
            && let Ok(mut running) = running().lock()
        {
            running.remove(&season_id);
        }
    }

    /// Analyses every episode of a season. Public for the scheduled task and
    /// tests; normally started on demand.
    pub fn analyze_season(
        &self,
        series_id: volt_model::identity::ids::SeriesId,
        season_id: SeasonId,
    ) -> Result<()> {
        let mut episodes = self
            .repo
            .list_episodes_for_series(series_id)?
            .into_iter()
            .filter(|episode| episode.season_id == season_id)
            .collect::<Vec<_>>();
        episodes.sort_by_key(|episode| episode.episode_number);

        struct Prepared {
            item_id: String,
            path: String,
            signature: String,
            duration_ms: Option<u64>,
            chapters: Vec<DetectedSegment>,
            intro: Vec<u32>,
            credits: Vec<u32>,
            credits_offset_ms: u64,
        }
        let mut prepared = Vec::new();
        for episode in episodes {
            let sources = self.repo.list_media_sources_for_episode(episode.id)?;
            let Some(source) = available(&sources) else {
                continue;
            };
            let details = technical_details(source);
            prepared.push(Prepared {
                item_id: episode.id.to_string(),
                path: source.path.clone(),
                signature: signature(source),
                duration_ms: details.as_ref().and_then(|d| d.duration_ms),
                chapters: chapters_of(details.as_ref()),
                intro: Vec::new(),
                credits: Vec::new(),
                credits_offset_ms: 0,
            });
        }
        if prepared.is_empty() {
            return Ok(());
        }
        let needs_audio = prepared.len() > 1
            && prepared.iter().any(|item| {
                !item.chapters.iter().any(|s| s.kind == SegmentType::Intro)
                    || !item.chapters.iter().any(|s| s.kind == SegmentType::Outro)
            });
        if needs_audio && let Some(ffmpeg) = self.ffmpeg.as_deref() {
            for item in &mut prepared {
                let duration = item.duration_ms.unwrap_or(0);
                let intro_len = if duration > 0 {
                    INTRO_WINDOW_MS.min(duration / 2)
                } else {
                    INTRO_WINDOW_MS
                };
                item.intro = decode_fingerprint(ffmpeg, Path::new(&item.path), 0, intro_len)
                    .inspect_err(|error| tracing::debug!(%error, path = %item.path, "intro fingerprint failed"))
                    .unwrap_or_default();
                if duration > 0 {
                    let credits_len = CREDITS_WINDOW_MS.min(duration / 3);
                    item.credits_offset_ms = duration - credits_len;
                    item.credits = decode_fingerprint(
                        ffmpeg,
                        Path::new(&item.path),
                        item.credits_offset_ms,
                        credits_len,
                    )
                    .unwrap_or_default();
                }
            }
        }

        for index in 0..prepared.len() {
            let item = &prepared[index];
            let neighbours = [
                index.checked_sub(1),
                (index + 1 < prepared.len()).then_some(index + 1),
            ];
            let mut found = item.chapters.clone();
            let mut source = "chapters";
            if !found.iter().any(|s| s.kind == SegmentType::Intro) {
                let best = neighbours
                    .iter()
                    .flatten()
                    .filter_map(|&other| {
                        detect::longest_shared_region(&item.intro, &prepared[other].intro)
                    })
                    .filter(|region| {
                        let len = detect::frames_to_ms(region.len());
                        (detect::MIN_INTRO_MS..=detect::MAX_INTRO_MS).contains(&len)
                    })
                    .max_by_key(detect::SharedRegion::len);
                if let Some(region) = best {
                    found.push(DetectedSegment {
                        kind: SegmentType::Intro,
                        start_ms: detect::frames_to_ms(region.a_start),
                        end_ms: detect::frames_to_ms(region.a_end),
                    });
                    source = "audio_fingerprint";
                }
            }
            if !found.iter().any(|s| s.kind == SegmentType::Outro) {
                let best = neighbours
                    .iter()
                    .flatten()
                    .filter_map(|&other| {
                        detect::longest_shared_region(&item.credits, &prepared[other].credits)
                    })
                    .filter(|region| detect::frames_to_ms(region.len()) >= detect::MIN_CREDITS_MS)
                    .max_by_key(detect::SharedRegion::len);
                if let (Some(region), Some(duration)) = (best, item.duration_ms) {
                    let start = item.credits_offset_ms + detect::frames_to_ms(region.a_start);
                    let mut end = item.credits_offset_ms + detect::frames_to_ms(region.a_end);
                    if duration.saturating_sub(end) <= CREDITS_TAIL_SLACK_MS {
                        end = duration;
                    }
                    if end > start {
                        found.push(DetectedSegment {
                            kind: SegmentType::Outro,
                            start_ms: start,
                            end_ms: end,
                        });
                        source = "audio_fingerprint";
                    }
                }
            }
            self.replace_segments(&item.item_id, &item.signature, &found, source)?;
        }
        Ok(())
    }

    fn analysis_signature(&self, item_id: &str) -> Result<Option<String>> {
        let db = self.db.clone();
        let item_id = item_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                db.read_exec(),
                "SELECT source_signature FROM media_segment_analysis WHERE item_id={}",
                &[SqlArg::Text(item_id)],
            )
            .await?
            .map(|row| row.text("source_signature"))
            .transpose()
        })
    }

    pub fn stored_segments(&self, item_id: &str) -> Result<Vec<MediaSegment>> {
        let db = self.db.clone();
        let item_id = item_id.to_string();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                db.read_exec(),
                "SELECT segment_id, item_id, segment_type, start_ms, end_ms FROM media_segments WHERE item_id={} ORDER BY start_ms",
                &[SqlArg::Text(item_id)],
            )
            .await?;
            rows.into_iter()
                .map(|row| {
                    Ok(MediaSegment {
                        id: row.text("segment_id")?,
                        item_id: row.text("item_id")?,
                        kind: SegmentType::parse(&row.text("segment_type")?)
                            .unwrap_or(SegmentType::Unknown),
                        start_ms: u64::try_from(row.i64("start_ms")?)?,
                        end_ms: u64::try_from(row.i64("end_ms")?)?,
                    })
                })
                .collect()
        })
    }

    pub fn replace_segments(
        &self,
        item_id: &str,
        signature: &str,
        segments: &[DetectedSegment],
        source: &str,
    ) -> Result<()> {
        let item_id = item_id.to_string();
        let signature = signature.to_string();
        let source = source.to_string();
        let segments = segments.to_vec();
        let db = self.db.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&db, "media_segments_replace", move |tx| {
                let item_id = item_id.clone();
                let signature = signature.clone();
                let source = source.clone();
                let segments = segments.clone();
                Box::pin(async move {
                    let now = TimestampMs::now().0 as i64;
                    tx.execute("DELETE FROM media_segments WHERE item_id={}", &[SqlArg::Text(item_id.clone())]).await?;
                    for segment in segments {
                        tx.execute(
                            "INSERT INTO media_segments(segment_id,item_id,segment_type,start_ms,end_ms,detection_source,created_at_ms) VALUES ({},{},{},{},{},{},{})",
                            &[
                                SqlArg::Text(uuid::Uuid::now_v7().to_string()),
                                SqlArg::Text(item_id.clone()),
                                SqlArg::Text(segment.kind.as_str().to_string()),
                                SqlArg::I64(segment.start_ms as i64),
                                SqlArg::I64(segment.end_ms as i64),
                                SqlArg::Text(source.clone()),
                                SqlArg::I64(now),
                            ],
                        )
                        .await?;
                    }
                    tx.execute(
                        "INSERT INTO media_segment_analysis(item_id,source_signature,analyzed_at_ms) VALUES ({},{},{}) ON CONFLICT(item_id) DO UPDATE SET source_signature=excluded.source_signature, analyzed_at_ms=excluded.analyzed_at_ms",
                        &[SqlArg::Text(item_id.clone()), SqlArg::Text(signature.clone()), SqlArg::I64(now)],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }
}

fn available(sources: &[MediaSourceRecord]) -> Option<&MediaSourceRecord> {
    sources
        .iter()
        .find(|source| source.availability == MediaSourceAvailability::Available)
}

fn signature(source: &MediaSourceRecord) -> String {
    // Bumping the prefix re-analyses everything after a detector change.
    format!("v1:{}:{}", source.id, source.source_signature_value)
}

fn technical_details(source: &MediaSourceRecord) -> Option<MediaSourceTechnicalDetails> {
    source
        .technical_details_json
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
}

fn chapters_of(details: Option<&MediaSourceTechnicalDetails>) -> Vec<DetectedSegment> {
    let Some(details) = details else {
        return Vec::new();
    };
    let chapters = details
        .chapters
        .iter()
        .map(|chapter| {
            (
                chapter.title.clone(),
                chapter.start_position_ms,
                chapter.end_position_ms,
            )
        })
        .collect::<Vec<_>>();
    detect::chapter_segments(&chapters, details.duration_ms)
}

/// Decodes `[start_ms, start_ms + length_ms)` of the file's first audio track
/// to mono PCM with ffmpeg and fingerprints it.
fn decode_fingerprint(
    ffmpeg: &Path,
    path: &Path,
    start_ms: u64,
    length_ms: u64,
) -> Result<Vec<u32>> {
    if length_ms == 0 {
        bail!("empty window");
    }
    let mut child = Command::new(ffmpeg)
        .args(["-nostdin", "-v", "error", "-ss"])
        .arg(format!("{:.3}", start_ms as f64 / 1000.0))
        .arg("-t")
        .arg(format!("{:.3}", length_ms as f64 / 1000.0))
        .arg("-i")
        .arg(path)
        .args(["-map", "0:a:0", "-vn", "-sn", "-ac", "1", "-ar"])
        .arg(detect::SAMPLE_RATE.to_string())
        .args(["-f", "s16le", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("start ffmpeg for audio fingerprint")?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .context("ffmpeg stdout")?
        .read_to_end(&mut bytes)?;
    let status = child.wait()?;
    if !status.success() && bytes.is_empty() {
        bail!("ffmpeg could not decode audio ({status})");
    }
    let samples = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    Ok(detect::fingerprint(&samples))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encodes `pre` seconds of noise, a shared 40 s "theme", then `post`
    /// seconds of other noise, as AAC, the way a real episode would be stored.
    fn episode(ffmpeg: &Path, dir: &Path, name: &str, seed: u32, pre: u32, post: u32) -> PathBuf {
        let path = dir.join(name);
        let status = Command::new(ffmpeg)
            .args(["-v", "error", "-y"])
            .args([
                "-f",
                "lavfi",
                "-i",
                &format!("anoisesrc=d={pre}:c=pink:r=44100:a=0.3:s={seed}"),
            ])
            .args([
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=d=40:c=brown:r=44100:a=0.4:s=4242",
            ])
            .args([
                "-f",
                "lavfi",
                "-i",
                &format!("anoisesrc=d={post}:c=pink:r=44100:a=0.3:s={}", seed + 1),
            ])
            .args([
                "-filter_complex",
                "[0][1][2]concat=n=3:v=0:a=1",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
            ])
            .arg(&path)
            .status()
            .expect("run ffmpeg");
        assert!(status.success());
        path
    }

    #[test]
    fn finds_a_shared_theme_in_encoded_files() {
        let Some(ffmpeg) = [
            "/usr/bin/ffmpeg",
            "/usr/local/bin/ffmpeg",
            "/opt/homebrew/bin/ffmpeg",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file()) else {
            eprintln!("skipping: ffmpeg not installed");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let a = episode(&ffmpeg, dir.path(), "a.m4a", 1, 20, 30);
        let b = episode(&ffmpeg, dir.path(), "b.m4a", 7, 65, 20);
        let fa = decode_fingerprint(&ffmpeg, &a, 0, 120_000).unwrap();
        let fb = decode_fingerprint(&ffmpeg, &b, 0, 120_000).unwrap();
        let region = detect::longest_shared_region(&fa, &fb).unwrap();
        let (start_a, start_b, len) = (
            detect::frames_to_ms(region.a_start),
            detect::frames_to_ms(region.b_start),
            detect::frames_to_ms(region.len()),
        );
        assert!(start_a.abs_diff(20_000) < 1_500, "{start_a}");
        assert!(start_b.abs_diff(65_000) < 1_500, "{start_b}");
        assert!(len.abs_diff(40_000) < 2_000, "{len}");
    }
}
