//! `/Items` listings as Jellyfin apps ask for them: episodes, filters, sorting and paging.

use std::sync::Arc;

use anyhow::Result;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::{TempDir, tempdir};
use tower::ServiceExt;
use volt_model::library::{MediaAudioTrack, MediaSourceTechnicalDetails};
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::{App, AppConfig};

struct Server {
    router: Router,
    token: String,
    user_id: String,
    _files: TempDir,
}

impl Server {
    fn new() -> Result<Self> {
        let files = tempdir()?;
        let config = AppConfig {
            database_path: files.path().join("volt.sqlite3"),
            search_data_dir: files.path().join("search-data"),
            ..AppConfig::default()
        };
        let app = Arc::new(App::new(config)?);
        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        let token = app
            .sign_in(SignInCommand {
                username: "owner".to_string(),
                password: "secret-password".to_string(),
                device: DeviceRegistration {
                    client_device_id: "items-listing".to_string(),
                    name: "Owner Web".to_string(),
                    platform: "web".to_string(),
                },
                request_is_remote: false,
            })?
            .access_token;
        let actor = app.authenticate_access_token(&token, false)?;
        for (name, kind, paths) in [
            (
                "Films",
                "movies",
                ["Zulu (1964).mp4", "Arrival (2016).mp4", "Heat (1995).mp4"],
            ),
            (
                "Shows",
                "tvshows",
                [
                    "Severance/Season 01/Severance S01E01.mkv",
                    "Severance/Season 01/Severance S01E02.mkv",
                    "Severance/Season 02/Severance S02E01.mkv",
                ],
            ),
        ] {
            let folder = files.path().join(name);
            for path in paths {
                let path = folder.join(path);
                std::fs::create_dir_all(path.parent().expect("media folder"))?;
                std::fs::write(&path, path.display().to_string())?;
            }
            std::fs::write(
                folder.join("Arrival (2016).en.srt"),
                "1\n00:00:01,000 --> 00:00:02,000\nHello\n",
            )?;
            let root = app.add_library_root(
                &actor,
                AddLibraryRoot {
                    name: name.to_string(),
                    path: folder.display().to_string(),
                    collection_type: Some(kind.to_string()),
                },
            )?;
            app.scan_library_root(&actor, root.id)?;
        }
        let sqlite = app.datastore().sqlite_services().expect("SQLite");
        let repository = StoreLibraryRepository::new(sqlite.datastore());
        for candidate in app.library_ingest_candidates(&actor, None)? {
            repository.apply_probe_success(candidate.media_source.id, &technical_details())?;
        }
        app.resolve_pending_library_metadata(&actor, 10)?;
        let user_id = actor.user_id().expect("signed-in user").to_string();
        let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            4601,
        ))));
        Ok(Self {
            router,
            token,
            user_id,
            _files: files,
        })
    }

    async fn request(&self, method: Method, uri: &str) -> Result<(StatusCode, Value)> {
        self.send(method, uri, Value::Null).await
    }

    async fn send(&self, method: Method, uri: &str, body: Value) -> Result<(StatusCode, Value)> {
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {}", self.token))
                    .header(CONTENT_TYPE, "application/json")
                    .body(body)?,
            )
            .await?;
        let status = response.status();
        let body = to_bytes(response.into_body(), 1024 * 1024).await?;
        Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }

    async fn items(&self, query: &str) -> Result<Value> {
        let uri = format!("/Items?UserId={}&{query}", self.user_id);
        let (status, body) = self.request(Method::GET, &uri).await?;
        assert_eq!(status, StatusCode::OK, "{query}");
        Ok(body)
    }

    async fn names(&self, query: &str) -> Result<Vec<String>> {
        Ok(values(&self.items(query).await?, "Name"))
    }
}

/// A phone video: "Constrained Baseline" and stored in an MKV file.
fn technical_details() -> MediaSourceTechnicalDetails {
    MediaSourceTechnicalDetails {
        duration_ms: Some(90_000),
        container: Some("matroska".to_string()),
        video_codec: Some("h264".to_string()),
        video_profile: Some("Constrained Baseline".to_string()),
        video_level: Some("30".to_string()),
        video_bit_depth: Some(8),
        video_ref_frames: Some(1),
        video_is_interlaced: Some(false),
        video_rotation_degrees: None,
        video_sample_aspect_ratio: None,
        video_display_aspect_ratio: None,
        video_is_anamorphic: Some(false),
        video_chroma_subsampling: Some("4:2:0".to_string()),
        video_color_range: None,
        video_color_range_type: Some("sdr".to_string()),
        video_color_space: None,
        video_color_transfer: None,
        video_color_primaries: None,
        video_dovi_profile: None,
        video_dovi_level: None,
        video_dovi_bl_signal_compatibility_id: None,
        width: Some(1280),
        height: Some(720),
        frame_rate: Some(30.0),
        bitrate_bps: Some(2_500_000),
        audio_tracks: vec![MediaAudioTrack {
            stream_index: 1,
            codec: Some("aac".to_string()),
            profile: None,
            language: None,
            channels: Some(2),
            bitrate_bps: Some(128_000),
            sample_rate_hz: Some(48_000),
            bit_depth: None,
            channel_layout: None,
            is_default: true,
            title: None,
        }],
        subtitle_tracks: Vec::new(),
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

fn values(listing: &Value, field: &str) -> Vec<String> {
    listing["Items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item[field].as_str().unwrap_or_default().to_string())
        .collect()
}

fn numbers(listing: &Value) -> Vec<(u64, u64)> {
    listing["Items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            (
                item["ParentIndexNumber"].as_u64().unwrap_or_default(),
                item["IndexNumber"].as_u64().unwrap_or_default(),
            )
        })
        .collect()
}

#[tokio::test]
async fn sorts_and_pages_titles() -> Result<()> {
    let server = Server::new()?;
    let films = "Recursive=true&IncludeItemTypes=Movie";
    assert_eq!(
        server.names(&format!("{films}&SortBy=SortName")).await?,
        ["Arrival", "Heat", "Zulu"]
    );
    assert_eq!(
        server
            .names(&format!(
                "{films}&SortBy=ProductionYear&SortOrder=Descending"
            ))
            .await?,
        ["Arrival", "Heat", "Zulu"]
    );
    let page = server
        .items(&format!("{films}&SortBy=SortName&StartIndex=1&Limit=1"))
        .await?;
    assert_eq!(values(&page, "Name"), ["Heat"]);
    assert_eq!(page["TotalRecordCount"], 3);
    assert_eq!(page["StartIndex"], 1);

    let total_only = server.items(&format!("{films}&Limit=0")).await?;
    assert_eq!(total_only["TotalRecordCount"], 3);
    assert!(values(&total_only, "Name").is_empty());
    assert_eq!(server.names(&format!("{films}&Limit=500")).await?.len(), 3);
    assert_eq!(
        server
            .names(&format!("{films}&Years=1964,1995"))
            .await?
            .len(),
        2
    );
    assert_eq!(
        server.names(&format!("{films}&NameStartsWith=h")).await?,
        ["Heat"]
    );
    Ok(())
}

#[tokio::test]
async fn lists_seasons_and_episodes() -> Result<()> {
    let server = Server::new()?;
    let episodes = server
        .items("Recursive=true&IncludeItemTypes=Episode&SortBy=ParentIndexNumber,IndexNumber")
        .await?;
    assert_eq!(numbers(&episodes), [(1, 1), (1, 2), (2, 1)]);
    let newest = server
        .items("Recursive=true&IncludeItemTypes=Episode&SortBy=ParentIndexNumber,IndexNumber&SortOrder=Descending")
        .await?;
    assert_eq!(numbers(&newest), [(2, 1), (1, 2), (1, 1)]);

    // Apps written in some languages repeat a list parameter instead of using commas.
    let mixed = server
        .items("Recursive=true&IncludeItemTypes=Movie&IncludeItemTypes=Series")
        .await?;
    assert_eq!(mixed["TotalRecordCount"], 4);

    let series = server
        .items("Recursive=true&IncludeItemTypes=Series")
        .await?;
    let series_id = values(&series, "Id").remove(0);
    let seasons = server.items(&format!("ParentId={series_id}")).await?;
    assert_eq!(values(&seasons, "Type"), ["Season", "Season"]);
    let season_id = values(&seasons, "Id").remove(0);
    let in_season = server.items(&format!("ParentId={season_id}")).await?;
    assert_eq!(numbers(&in_season), [(1, 1), (1, 2)]);
    let in_series = server
        .items(&format!(
            "ParentId={series_id}&Recursive=true&IncludeItemTypes=Episode"
        ))
        .await?;
    assert_eq!(in_series["TotalRecordCount"], 3);
    Ok(())
}

#[tokio::test]
async fn filters_by_what_was_watched() -> Result<()> {
    let server = Server::new()?;
    let films = "Recursive=true&IncludeItemTypes=Movie&SortBy=SortName";
    assert_eq!(
        server
            .names(&format!("{films}&Filters=IsUnplayed"))
            .await?
            .len(),
        3
    );
    let heat = values(
        &server
            .items(&format!("{films}&NameStartsWith=Heat"))
            .await?,
        "Id",
    )
    .remove(0);
    let played = format!("/Users/{}/PlayedItems/{heat}", server.user_id);
    let (status, _) = server.request(Method::POST, &played).await?;
    assert_eq!(status, StatusCode::OK);

    assert_eq!(
        server.names(&format!("{films}&Filters=IsUnplayed")).await?,
        ["Arrival", "Zulu"]
    );
    assert_eq!(
        server.names(&format!("{films}&IsPlayed=true")).await?,
        ["Heat"]
    );
    assert!(
        server
            .names(&format!("{films}&Filters=IsFavorite"))
            .await?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn finds_items_by_id() -> Result<()> {
    let server = Server::new()?;
    let films = server
        .items("Recursive=true&IncludeItemTypes=Movie&SortBy=SortName")
        .await?;
    let ids = values(&films, "Id");
    let unknown = "00000000000000000000000000000001";
    assert_eq!(
        server
            .names(&format!("Ids={},{unknown},{}", ids[2], ids[0]))
            .await?,
        ["Zulu", "Arrival"]
    );

    let (status, _) = server.request(Method::DELETE, "/Items/not-an-id").await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = server
        .request(Method::DELETE, &format!("/Items?Ids={},not-an-id", ids[0]))
        .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        server
            .names("Recursive=true&IncludeItemTypes=Movie")
            .await?
            .len(),
        3
    );
    Ok(())
}

#[tokio::test]
async fn plays_the_original_file_when_the_app_can() -> Result<()> {
    let server = Server::new()?;
    let films = server
        .items("Recursive=true&IncludeItemTypes=Movie&SortBy=SortName")
        .await?;
    let uri = format!("/Items/{}/PlaybackInfo", values(&films, "Id")[0]);
    let request = |container: &str| {
        serde_json::json!({
            "SubtitleStreamIndex": -1,
            "DeviceProfile": {
                "MaxStreamingBitrate": 120_000_000,
                "DirectPlayProfiles": [{
                    "Type": "Video",
                    "Container": container,
                    "VideoCodec": "h264",
                    "AudioCodec": "aac"
                }]
            }
        })
    };

    let (status, info) = server.send(Method::POST, &uri, request("mp4,mkv")).await?;
    assert_eq!(status, StatusCode::OK);
    let source = &info["MediaSources"][0];
    assert_eq!(source["SupportsDirectPlay"], true);
    assert_eq!(source["Container"], "mkv");
    let subtitle = &source["MediaStreams"][2];
    assert_eq!(subtitle["Type"], "Subtitle");
    assert!(
        subtitle["DeliveryUrl"].is_string(),
        "a subtitle file is ready the first time the video plays: {subtitle}"
    );
    assert_eq!(source["MediaStreams"][0]["Level"], 30.0);
    assert_eq!(source["MediaStreams"][0]["VideoRangeType"], "SDR");

    let (status, info) = server.send(Method::POST, &uri, request("mp4")).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["MediaSources"][0]["SupportsDirectPlay"], false);
    Ok(())
}
