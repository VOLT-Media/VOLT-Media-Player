use super::*;
use volt_model::identity::ids::{LibraryId, MediaSourceId};
use volt_model::library::{MediaSourceAvailability, MediaSourceProbeStatus};

const GIB: u64 = 1024 * 1024 * 1024;

fn source(name: &str, size: u64) -> MediaSourceRecord {
    MediaSourceRecord {
        id: MediaSourceId::new(),
        library_root_id: LibraryId::new(),
        owner_kind: None,
        owner_id: None,
        path: format!("/films/{name}"),
        relative_path: name.to_string(),
        display_name: name.to_string(),
        file_size_bytes: size,
        modified_at_ms: 1,
        source_signature_scheme: "test".to_string(),
        source_signature_value: "1".to_string(),
        file_signature: "1".to_string(),
        availability: MediaSourceAvailability::Available,
        probe_status: MediaSourceProbeStatus::Ready,
        probe_error: None,
        technical_details_json: None,
        created_at_ms: 1,
        updated_at_ms: 1,
        last_seen_at_ms: 1,
        unavailable_at_ms: None,
    }
}

fn details(value: serde_json::Value) -> MediaSourceTechnicalDetails {
    let mut base = serde_json::json!({
        "duration_ms": 7_200_000, "container": "matroska,webm", "video_codec": "hevc",
        "video_profile": "Main 10", "video_level": "153", "video_bit_depth": 10,
        "video_chroma_subsampling": "4:2:0", "width": 3840, "height": 1600, "frame_rate": 24.0,
        "bitrate_bps": 20_000_000, "subtitle_tracks": [],
        "audio_tracks": [
            {"stream_index": 1, "codec": "truehd", "language": "eng", "channels": 8, "is_default": true},
            {"stream_index": 2, "codec": "ac3", "language": "eng", "channels": 6, "is_default": false},
            {"stream_index": 3, "codec": "aac", "language": "fre", "channels": 2, "is_default": false}
        ]
    });
    base.as_object_mut()
        .expect("an object")
        .extend(value.as_object().expect("an object").clone());
    serde_json::from_value(base).expect("technical details")
}

fn phone(hdr: bool, containers: &[&str]) -> PlaybackProfile {
    serde_json::from_value(serde_json::json!({
        "browser_family": "volt_exoplayer", "supports_native_audio_tracks": true,
        "supported_direct_play_containers": containers,
        "supported_video_codecs": [
            {"codec": "h264", "profiles": ["high"]}, {"codec": "hevc", "profiles": ["main", "main10"]}
        ],
        "supported_audio_codecs": [
            {"codec": "aac", "max_channels": 8}, {"codec": "ac3", "max_channels": 6}
        ],
        "supports_text_subtitles": true, "supports_image_subtitles": false,
        "supports_hdr": hdr, "supports_dolby_vision": false, "supports_hls_fmp4": true
    }))
    .expect("a device profile")
}

fn plan(
    details: &MediaSourceTechnicalDetails,
    profile: &PlaybackProfile,
    quality: OfflineQuality,
    subtitles: Vec<OfflineSubtitleChoice>,
) -> Option<OfflineDownloadPlan> {
    plan_offline_download(&source("Film.mkv", 18 * GIB), details, profile, quality, subtitles)
        .expect("a plan")
}

fn subtitle(external: bool) -> OfflineSubtitleChoice {
    OfflineSubtitleChoice {
        stream_index: 9,
        external,
        language: Some("en".to_string()),
        title: None,
        is_forced: false,
        is_sdh: false,
    }
}

#[test]
fn a_device_that_opens_the_original_gets_it_untouched() {
    let device = phone(true, &["mp4", "mkv"]);
    let direct = plan(&details(serde_json::json!({})), &device, OfflineQuality::Original, vec![
        subtitle(false),
    ])
    .expect("the original");
    assert_eq!(direct.method, OfflineMethod::Direct);
    assert_eq!(direct.estimated_bytes, 18 * GIB);

    // Subtitles in a separate file only travel inside a new one.
    let with_file = plan(&details(serde_json::json!({})), &device, OfflineQuality::Original, vec![
        subtitle(true),
    ])
    .expect("the original");
    assert_eq!(with_file.method, OfflineMethod::Remux);
}

#[test]
fn copied_files_start_with_sound_the_device_can_play() {
    let device = phone(true, &["mp4"]);
    let plan = plan(&details(serde_json::json!({})), &device, OfflineQuality::Original, Vec::new())
        .expect("the original");
    assert_eq!(plan.method, OfflineMethod::Remux);
    let audio = plan
        .audio
        .iter()
        .map(|track| (track.stream_index, track.copy, track.channels))
        .collect::<Vec<_>>();
    assert_eq!(audio, [(2, true, 6), (1, false, 6), (3, true, 2)]);
}

#[test]
fn hdr_is_only_kept_for_a_screen_that_shows_it() {
    let hdr = details(serde_json::json!({"video_color_transfer": "smpte2084"}));
    let original = |shows_hdr| {
        plan(&hdr, &phone(shows_hdr, &["mp4"]), OfflineQuality::Original, Vec::new())
            .expect("the original")
    };
    assert_eq!(original(true).method, OfflineMethod::Remux);
    assert_eq!(original(false).method, OfflineMethod::Convert);
    assert!(original(false).tone_map);
}

#[test]
fn smaller_qualities_keep_the_shape_and_one_track_per_language() {
    let plan = plan(
        &details(serde_json::json!({})),
        &phone(true, &["mkv"]),
        OfflineQuality::Medium,
        Vec::new(),
    )
    .expect("a smaller file");
    assert_eq!(plan.method, OfflineMethod::Convert);
    assert_eq!((plan.width, plan.height), (Some(1280), Some(532)));
    assert_eq!(
        plan.audio.iter().map(|track| track.stream_index).collect::<Vec<_>>(),
        [1, 3]
    );
    assert!(plan.audio.iter().all(|track| track.channels == 2));
    assert_eq!(plan.estimated_bytes, (4_000_000 + 320_000) * 7_200 / 8);
}

#[test]
fn a_quality_that_saves_nothing_is_not_made() {
    let small = details(serde_json::json!({"width": 1280, "height": 720, "bitrate_bps": 3_000_000}));
    let device = phone(true, &["mkv"]);
    assert_eq!(plan(&small, &device, OfflineQuality::High, Vec::new()), None);
    assert_eq!(plan(&small, &device, OfflineQuality::Medium, Vec::new()), None);
    let low = plan(&small, &device, OfflineQuality::Low, Vec::new()).expect("a smaller file");
    assert_eq!((low.width, low.height), (Some(852), Some(480)));
}

#[test]
fn a_prepared_file_belongs_to_one_version_of_one_film() {
    let film = source("Film.mkv", GIB);
    let details = details(serde_json::json!({}));
    let plan = |quality| {
        plan_offline_download(&film, &details, &phone(true, &["mp4"]), quality, Vec::new())
            .expect("a plan")
            .expect("a file")
    };
    let key = |plan: &OfflineDownloadPlan, film: &MediaSourceRecord| {
        plan.prepared_key(film).expect("a key").expect("a new file")
    };
    let original = key(&plan(OfflineQuality::Original), &film);
    assert_eq!(original, key(&plan(OfflineQuality::Original), &film));
    assert_ne!(original, key(&plan(OfflineQuality::Low), &film));
    let mut replaced = film.clone();
    replaced.file_signature = "2".to_string();
    assert_ne!(original, key(&plan(OfflineQuality::Original), &replaced));
}
