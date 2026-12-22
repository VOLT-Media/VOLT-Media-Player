//! Finite HLS for native players. Each independently prepared fragment has its own
//! initialization section and discontinuity. The playlist is immutable and covers
//! the source timeline; requesting a distant fragment never requires encoding the
//! intervening film or replacing the lease used by AVPlayer.
use std::ffi::OsString;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};

use super::*;
use crate::media_runtime::stream::{HlsWorkerPlan, StreamWorkerCompilation};
use crate::runtime::process::ManagedProcess;

const INDEX_FILE: &str = "native-vod.json";
const CLIP_MS: u64 = 6_000;

#[derive(Debug, Serialize, Deserialize)]
struct VodIndex {
    boundaries_ms: Vec<u64>,
}

pub(super) fn uses_native_hls(profile: &PlaybackProfile) -> bool {
    let webkit = matches!(profile.browser_family.to_ascii_lowercase().as_str(), "safari" | "webkit");
    profile.supports_native_hls == Some(true)
        && (webkit || profile.supports_managed_hls == Some(false))
}

pub(super) fn is_native_vod(decision_json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(decision_json).ok()
        .and_then(|value| value.get("native_vod").and_then(|v| v.as_bool())) == Some(true)
}

pub(super) fn delivery(method: PlaybackMethod, lease: &StreamLeaseId, native: bool) -> StreamDeliveryUrls {
    let mut urls = super::delivery_urls(method, lease);
    if native {
        urls.variant_manifest_url = Some(format!("/media/leases/{lease}/native-vod.m3u8"));
    }
    urls
}

impl VodIndex {
    fn new(runtime_ms: u64, frame_rate: Option<f64>, keyframes: Option<&[u64]>) -> Result<Self> {
        // Bound manifest size even for malformed probe data. Library videos are finite.
        if runtime_ms == 0 || runtime_ms > 7 * 24 * 60 * 60 * 1000 {
            bail!("native HLS requires a valid, finite media runtime");
        }
        let mut boundaries_ms = vec![0];
        if let Some(keyframes) = keyframes {
            // Copy streams may only start at actual source keyframes.
            for &point in keyframes {
                if point < runtime_ms && point >= boundaries_ms.last().unwrap() + CLIP_MS {
                    boundaries_ms.push(point);
                }
            }
        } else {
            // Quantize each absolute boundary, not a rounded segment duration, so
            // 23.976/29.97 media cannot accumulate drift over a full movie.
            let fps = frame_rate.filter(|v| v.is_finite() && *v >= 1.0 && *v <= 240.0);
            let mut n = 1;
            loop {
                let nominal = (n * CLIP_MS) as f64;
                let boundary = fps.map_or(nominal, |fps| (nominal * fps / 1000.0).round() * 1000.0 / fps).round() as u64;
                if boundary >= runtime_ms { break; }
                boundaries_ms.push(boundary);
                n += 1;
            }
        }
        // Probe duration can include a few milliseconds of audio encoder padding
        // past the final video frame. Fold that tail into the preceding fragment.
        if boundaries_ms.len() > 1 && runtime_ms - boundaries_ms.last().unwrap() < 250 {
            boundaries_ms.pop();
        }
        boundaries_ms.push(runtime_ms);
        Ok(Self { boundaries_ms })
    }

    fn clip(&self, index: usize) -> Option<(u64, u64)> {
        Some((*self.boundaries_ms.get(index)?, *self.boundaries_ms.get(index.checked_add(1)?)?))
    }

    fn manifest(&self) -> String {
        let max_ms = self.boundaries_ms.windows(2).map(|pair| pair[1] - pair[0]).max().unwrap_or(CLIP_MS);
        let mut lines = vec![
            "#EXTM3U".into(), "#EXT-X-VERSION:7".into(),
            format!("#EXT-X-TARGETDURATION:{}", max_ms.div_ceil(1000)),
            "#EXT-X-MEDIA-SEQUENCE:0".into(), "#EXT-X-PLAYLIST-TYPE:VOD".into(),
            "#EXT-X-INDEPENDENT-SEGMENTS".into(),
        ];
        for (index, pair) in self.boundaries_ms.windows(2).enumerate() {
            if index > 0 { lines.push("#EXT-X-DISCONTINUITY".into()); }
            lines.push(format!("#EXT-X-MAP:URI=\"vod_{index:05}_init.mp4\""));
            lines.push(format!("#EXTINF:{:.3},", (pair[1] - pair[0]) as f64 / 1000.0));
            lines.push(format!("vod_{index:05}.m4s"));
        }
        lines.push("#EXT-X-ENDLIST".into());
        format!("{}\n", lines.join("\n"))
    }
}

fn fragment_identity(name: &str) -> Option<(usize, &'static str)> {
    let rest = name.strip_prefix("vod_")?;
    let (digits, file) = if let Some(digits) = rest.strip_suffix("_init.mp4") {
        (digits, "init.mp4")
    } else { (rest.strip_suffix(".m4s")?, "segment_00000.m4s") };
    if digits.is_empty() || digits.len() > 6 || !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
    Some((digits.parse().ok()?, file))
}

/// Keep codec, filters, bitrate, tracks and hardware selection from the ordinary
/// compiler. Only bound the output to one independently decodable fragment.
fn bound_compilation(compilation: &mut StreamWorkerCompilation, end_ms: u64, duration_ms: u64) -> Result<()> {
    let args = &mut compilation.process.args;
    for (flag, value) in [
        ("-hls_time", (duration_ms.div_ceil(1000) + 1).to_string()),
        ("-hls_playlist_type", "vod".into()),
        ("-start_number", "0".into()),
    ] {
        let position = args.iter().position(|arg| arg == flag).ok_or_else(|| anyhow!("HLS compiler missing {flag}"))?;
        *args.get_mut(position + 1).context("missing HLS argument")? = OsString::from(value);
    }
    // Existing -copyts preserves subtitle timing and A/V alignment. -to is an
    // absolute output timestamp; -t here would encode past the requested slice.
    compilation.insert_output_args(["-to", &format!("{:.3}", end_ms as f64 / 1000.0)]);
    Ok(())
}

/// -to compares decode times, so a copied film with B-frames also gets the first
/// pictures of the next fragment. Leave those out, or they would be shown twice.
fn trim_copied_end(compilation: &mut StreamWorkerCompilation, end_ms: u64, codec: Option<&str>) {
    let hevc = codec.is_some_and(|codec| matches!(codec.to_ascii_lowercase().as_str(), "hevc" | "h265"));
    // Pictures shown just before an HEVC keyframe often need it to decode, and the next
    // fragment cannot show them, so keep that keyframe here.
    let first_dropped = if hevc { end_ms as f64 + 1.5 } else { end_ms as f64 - 1.5 } / 1000.0;
    // Without -copytb a filtered copy has its times rounded to the average frame rate.
    compilation.insert_output_args([
        "-copytb", "1", "-bsf:v", &format!("noise=drop=gte(pts*tb\\,{first_dropped:.4})"),
    ]);
}

struct WorkerReservation {
    state: Arc<PlaybackRuntimeState>,
    session_id: PlaybackSessionId,
    lease_id: StreamLeaseId,
    generation: u64,
}

impl Drop for WorkerReservation {
    fn drop(&mut self) {
        super::hls_worker::cleanup_worker_handle(&self.state, self.session_id, &self.lease_id, self.generation);
    }
}

impl<R: LibraryRepository + Clone + 'static> PlaybackService<R> {
    pub(super) fn prepare_native_vod(&self, decision: &CachedDecision, lease: &StreamLeaseRow) -> Result<()> {
        let runtime = decision.technical_details.duration_ms.context("native HLS requires a probed runtime")?;
        let artifact = if decision.recommended_method == PlaybackMethod::HlsRemux {
            Some(self.artifacts.ready_seek_artifact(decision.source.id)?.context("native remux requires a ready keyframe index")?)
        } else { None };
        let index = VodIndex::new(runtime, decision.technical_details.frame_rate,
            artifact.as_ref().map(|artifact| artifact.seek_points_ms.as_slice()))?;
        let dir = Path::new(lease.work_directory.as_deref().context("missing HLS directory")?);
        fs::create_dir_all(dir)?;
        fs::write(dir.join(INDEX_FILE), serde_json::to_vec(&index)?)?;
        fs::write(dir.join(VARIANT_PLAYLIST_NAME), index.manifest())?;
        Ok(())
    }

    pub async fn lease_native_vod_segment(&self, lease_id: &StreamLeaseId, name: &str) -> Result<PathBuf, LeaseAccessError> {
        let (index_number, filename) = fragment_identity(name).ok_or(LeaseAccessError::Unknown)?;
        let access = self.lease_hls_access(lease_id)?;
        if !access.native_vod { return Err(LeaseAccessError::WrongScope); }
        let index: VodIndex = serde_json::from_slice(&fs::read(access.work_directory.join(INDEX_FILE)).map_err(|_| LeaseAccessError::Unknown)?)
            .map_err(|_| LeaseAccessError::Unknown)?;
        let (start, end) = index.clip(index_number).ok_or(LeaseAccessError::Unknown)?;
        let clip_dir = access.work_directory.join("vod").join(index_number.to_string());
        let path = clip_dir.join(filename);
        let ready = clip_dir.join("complete");
        if ready.is_file() && path.is_file() { return Ok(path); }

        // Serialize this lease's uncached fragments, including simultaneous init
        // and media requests. Weak entries are reclaimed as requests finish.
        let lock = {
            let mut locks = self.state.vod_locks.lock();
            locks.retain(|_, value| value.strong_count() > 0);
            if let Some(lock) = locks.get(lease_id).and_then(std::sync::Weak::upgrade) { lock }
            else {
                let lock = Arc::new(tokio::sync::Mutex::new(()));
                locks.insert(lease_id.clone(), Arc::downgrade(&lock));
                lock
            }
        };
        let _lock = timeout(self.startup_timeout, lock.lock()).await.map_err(|_| LeaseAccessError::WorkerStarting)?;
        // The lease may have ended or been revoked while this request waited.
        self.lease_hls_access(lease_id)?;
        if ready.is_file() && path.is_file() { return Ok(path); }
        let row = self.store.load_lease_access(lease_id).map_err(|_| LeaseAccessError::Unknown)?.ok_or(LeaseAccessError::Unknown)?;
        let _capacity = self.reserve_worker_slot(row.session.playback_session_id).map_err(|_| LeaseAccessError::WorkerStarting)?;
        let (tx, mut rx) = mpsc::unbounded_channel();
        {
            let mut workers = self.state.workers.lock();
            if workers.len() >= self.max_concurrent_workers || workers.contains_key(&row.session.playback_session_id) {
                self.record_worker_capacity_rejection();
                return Err(LeaseAccessError::WorkerStarting);
            }
            workers.insert(row.session.playback_session_id, ActiveWorkerHandle {
                lease_id: lease_id.clone(), stream_generation: row.lease.stream_generation, command_tx: tx, startup: None,
            });
            self.state.live_worker_leases.lock().insert(lease_id.clone());
        }
        let _reservation = WorkerReservation { state: self.state.clone(), session_id: row.session.playback_session_id,
            lease_id: lease_id.clone(), generation: row.lease.stream_generation };
        let result = async {
            if self.hls_workspace_usage_bytes()? >= self.hls_workspace_budget_bytes { bail!("HLS workspace budget exhausted"); }
            fs::create_dir_all(&clip_dir)?;
            let (source, details) = self.source_and_details_for_session(&row.session)?;
            let json = &row.session.decision_json;
            let plan = HlsWorkerPlan {
                method: row.session.selected_method, source_path: PathBuf::from(source.path), work_dir: clip_dir.clone(),
                start_position_ms: start, source_video: hls_source_video_from_details(&details),
                output_video_codec: hls_output_video_codec_from_decision_json(json),
                target_video_ref_frames: hls_target_video_ref_frames(json), target_video_level: hls_target_video_level(json),
                target_video_width: hls_target_video_width(json), target_video_height: hls_target_video_height(json),
                target_video_bitrate_bps: hls_target_video_bitrate_bps(json), output_audio_mode: hls_output_audio_mode(json),
                target_audio_bitrate_bps: hls_target_audio_bitrate_bps(json), target_audio_sample_rate_hz: hls_target_audio_sample_rate_hz(json),
                target_audio_channels: hls_target_audio_channels(json), tone_map_hdr_to_sdr: hls_tone_map_hdr_to_sdr(json),
                selected_audio_track_index: row.session.selected_audio_track_index,
                selected_subtitle_track: self.selected_subtitle_for_session(&row.session)?, transcode_execution_path: None,
            };
            let mut compiled = self.transcode.compile_hls_worker_with_derived_requirements(&plan)?;
            bound_compilation(&mut compiled.compilation, end, end - start)?;
            let mut fallback = None;
            if plan.method == PlaybackMethod::HlsRemux {
                compiled.compilation.start_on_keyframe(start);
                // FFmpeg before 5.0 cannot trim the end; the fragment still plays without that.
                fallback = Some(compiled.compilation.clone().process);
                trim_copied_end(&mut compiled.compilation, end,
                    plan.source_video.as_ref().and_then(|video| video.codec.as_deref()));
            }
            let mut process = ManagedProcess::spawn(compiled.compilation.process)?;
            let deadline = Instant::now() + self.startup_timeout;
            loop {
                tokio::select! {
                    _ = rx.recv() => {
                        process.terminate(Duration::from_secs(2)).await?;
                        bail!("native HLS preparation cancelled");
                    }
                    _ = sleep(Duration::from_millis(100)) => {
                        if let Some(status) = process.try_wait().await? {
                            if !status.success() {
                                let Some(untrimmed) = fallback.take() else { bail!("native HLS encoder exited with {status}") };
                                process = ManagedProcess::spawn(untrimmed)?;
                                continue;
                            }
                            break;
                        }
                        if Instant::now() >= deadline { bail!("native HLS fragment preparation timed out"); }
                        if self.store.load_lease_access(lease_id)?.is_none() { bail!("native HLS lease revoked"); }
                    }
                }
            }
            // Publish only after the process has closed both files. A failed or
            // cancelled attempt must never expose a partial init/media pair.
            let playlist = fs::read_to_string(clip_dir.join(VARIANT_PLAYLIST_NAME))?;
            if !playlist.contains("#EXT-X-ENDLIST") || playlist.matches("#EXTINF:").count() != 1
                || !clip_dir.join(INIT_SEGMENT_NAME).is_file() || !clip_dir.join("segment_00000.m4s").is_file() {
                bail!("native HLS encoder did not produce a complete fragment");
            }
            fs::write(&ready, [])?;
            Ok::<_, anyhow::Error>(())
        }.await;
        if let Err(error) = result {
            tracing::warn!(%error, "native HLS fragment preparation failed");
            // Transient failures remain retryable; the lease and previously
            // prepared fragments stay usable.
            return Err(LeaseAccessError::WorkerStarting);
        }
        self.lease_hls_access(lease_id)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_vod_timeline_has_no_fractional_frame_drift() {
        let index = VodIndex::new(5_301_376, Some(24_000.0 / 1001.0), None).unwrap();
        let manifest = index.manifest();
        let total: f64 = manifest.lines().filter_map(|line| line.strip_prefix("#EXTINF:"))
            .map(|value| value.trim_end_matches(',').parse::<f64>().unwrap()).sum();
        assert!((total - 5301.376).abs() < 0.001);
        assert!(manifest.ends_with("#EXT-X-ENDLIST\n"));
        assert!(manifest.contains("#EXT-X-PLAYLIST-TYPE:VOD"));
        assert_eq!(manifest.matches("#EXT-X-MAP:").count(), index.boundaries_ms.len() - 1);
        assert!(index.clip(usize::MAX).is_none());
    }

    #[test]
    fn remux_uses_real_keyframes_and_keeps_final_partial_segment() {
        let index = VodIndex::new(22_900, None, Some(&[0, 2500, 8300, 9100, 18100, 21000])).unwrap();
        assert_eq!(index.boundaries_ms, vec![0, 8300, 18100, 22900]);
        assert!(index.manifest().contains("#EXT-X-TARGETDURATION:10"));
        assert!(index.manifest().contains("#EXTINF:4.800,"));
    }

    fn media_tool(name: &str, args: &[&str]) -> String {
        let output = std::process::Command::new(name).args(args).output().unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }

    fn packet_times(path: &Path, stream: &str) -> Vec<f64> {
        let mut times: Vec<f64> = media_tool("ffprobe", &["-v", "error", "-select_streams", stream, "-show_entries",
            "packet=pts_time", "-of", "csv=p=0", path.to_str().unwrap()])
            .lines().filter_map(|line| line.trim_end_matches(',').parse().ok()).collect();
        times.sort_by(f64::total_cmp);
        times
    }

    /// Matroska with B-frames: FFmpeg's own seek lands on an earlier keyframe.
    #[test]
    fn copied_fragments_hold_exactly_their_part_of_the_film() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("film.mkv");
        media_tool("ffmpeg", &["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=24000/1001:d=30",
            "-f", "lavfi", "-i", "sine=r=48000:d=30", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p",
            "-bf", "3", "-g", "96", "-sc_threshold", "0", "-c:a", "aac", source.to_str().unwrap()]);
        let ffmpeg = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|directory| directory.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX)))
            .find(|path| path.is_file()).unwrap();
        let config = AppConfig { media_ffmpeg_path: Some(ffmpeg), ..AppConfig::default() };
        let service = TranscodeService::new(&config);
        // Every keyframe is 96 frames, 4.004 s, after the last.
        let (start, end) = (8_008, 16_016);
        for audio in [HlsOutputAudioMode::Copy, HlsOutputAudioMode::Aac] {
            let work_dir = temp.path().join(format!("{audio:?}"));
            fs::create_dir_all(&work_dir).unwrap();
            let plan = HlsWorkerPlan {
                method: PlaybackMethod::HlsRemux, source_path: source.clone(), work_dir: work_dir.clone(), start_position_ms: start,
                source_video: None, output_video_codec: HlsOutputVideoCodec::H264, target_video_ref_frames: None,
                target_video_level: None, target_video_width: None, target_video_height: None, target_video_bitrate_bps: None,
                output_audio_mode: audio, target_audio_bitrate_bps: None, target_audio_sample_rate_hz: None,
                target_audio_channels: None, tone_map_hdr_to_sdr: false, selected_audio_track_index: None,
                selected_subtitle_track: None, transcode_execution_path: None,
            };
            let mut compilation = service.compile_hls_worker(&plan).unwrap();
            bound_compilation(&mut compilation, end, end - start).unwrap();
            compilation.start_on_keyframe(start);
            trim_copied_end(&mut compilation, end, Some("h264"));
            let output = std::process::Command::new("ffmpeg").args(&compilation.process.args).current_dir(&work_dir).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert!(!work_dir.join("segment_00001.m4s").exists(), "one fragment, not two");
            let joined = work_dir.join("joined.mp4");
            fs::write(&joined, [fs::read(work_dir.join(INIT_SEGMENT_NAME)).unwrap(),
                fs::read(work_dir.join("segment_00000.m4s")).unwrap()].concat()).unwrap();

            let video = packet_times(&joined, "v:0");
            assert_eq!(video.len(), 192, "{audio:?}");
            assert!((video[0] - 8.008).abs() < 0.002, "{audio:?} starts at {}", video[0]);
            assert!(video[191] < 16.016 - 0.04, "{audio:?} ends at {}", video[191]);
            let sound = packet_times(&joined, "a:0");
            assert!((sound[0] - 8.008).abs() < 0.05, "{audio:?} sound starts at {}", sound[0]);
        }
    }

    #[test]
    fn native_fragment_names_are_strict_and_bounded() {
        assert_eq!(fragment_identity("vod_00002_init.mp4"), Some((2, "init.mp4")));
        assert_eq!(fragment_identity("vod_00002.m4s"), Some((2, "segment_00000.m4s")));
        for name in ["../vod_2.m4s", "vod_-1.m4s", "vod_9999999.m4s", "vod_2/3.m4s", "init.mp4"] {
            assert_eq!(fragment_identity(name), None);
        }
        assert!(VodIndex::new(0, None, None).is_err());
        assert!(VodIndex::new(u64::MAX, None, None).is_err());
    }
}
