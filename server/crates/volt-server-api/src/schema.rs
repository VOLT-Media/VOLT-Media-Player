use std::net::SocketAddr;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use anyhow::Result;
use async_graphql::http::{ALL_WEBSOCKET_PROTOCOLS, GraphQLPlaygroundConfig, playground_source};
use async_graphql::parser::types::{DocumentOperations, OperationType, Selection};
use async_graphql::{Data, ErrorExtensions, MergedObject, MergedSubscription, Schema, ServerError};
use async_graphql_axum::{GraphQLProtocol, GraphQLRequest, GraphQLResponse, GraphQLWebSocket};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::http::HeaderName;
use axum::http::HeaderValue;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::http::header::{
    ACCEPT_RANGES, AUTHORIZATION, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH,
    CONTENT_RANGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE, RANGE,
};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio::sync::watch;
use tokio_util::io::ReaderStream;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tracing::{info, warn};
use volt_model::identity::ids::{MediaSourceId, StreamLeaseId};
use volt_server_core::casting::CastSettings;
use volt_server_core::clients::model::{AuthorizedClient, ClientAuthorizationState};
use volt_server_core::operations::registry::RouteGroup;
use volt_server_core::playback::service::{HlsSubtitleRendition, LeaseAccessError};
use volt_server_core::{App, AppConfig};

use crate::artifacts::mutation::ArtifactsMutation;
use crate::artifacts::query::ArtifactsQuery;
use crate::artifacts::subscription::ArtifactsSubscription;
use crate::artwork::mutation::ArtworkMutation;
use crate::artwork::query::ArtworkQuery;
use crate::artwork::subscription::ArtworkSubscription;
use crate::audit::query::AuditQuery;
use crate::collections::mutation::CollectionsMutation;
use crate::collections::query::CollectionsQuery;
use crate::collections::subscription::CollectionsSubscription;
use crate::context::{
    ApiContext, RequestAction, RequestActor, RequestClient, RequestCookies, RequestMetadata,
    ResponseCookies,
};
use crate::devices::mutation::DevicesMutation;
use crate::devices::query::DevicesQuery;
use crate::devices::subscription::DevicesSubscription;
use crate::events::query::EventsQuery;
use crate::events::subscription::EventsSubscription;
use crate::identity::clients::{
    CLIENT_TOKEN_COOKIE_NAME, CLIENT_TOKEN_HEADER_NAME, ClientsMutation, ClientsQuery,
};
use crate::identity::mutation::IdentityMutation;
use crate::identity::query::IdentityQuery;
use crate::identity::subscription::IdentitySubscription;
use crate::jobs::mutation::JobsMutation;
use crate::jobs::query::JobsQuery;
use crate::jobs::subscription::JobsSubscription;
use crate::library::mutation::LibraryMutation;
use crate::library::query::LibraryQuery;
use crate::library::subscription::LibrarySubscription;
use crate::operations::mutation::OperationsMutation;
use crate::operations::query::OperationsQuery;
use crate::operations::subscription::OperationsSubscription;
use crate::personalization::mutation::PersonalizationMutation;
use crate::personalization::query::PersonalizationQuery;
use crate::personalization::recommendations::{RecommendationMutation, RecommendationQuery};
use crate::personalization::subscription::PersonalizationSubscription;
use crate::playback::mutation::PlaybackMutation;
use crate::playback::query::PlaybackQuery;
use crate::playback::subscription::PlaybackSubscription;
use crate::playlists::mutation::PlaylistsMutation;
use crate::playlists::query::PlaylistsQuery;
use crate::playlists::subscription::PlaylistsSubscription;
use crate::search::query::SearchQuery;
use crate::titles::{mutation::TitlesMutation, query::TitlesQuery};

const DEFAULT_HLS_SUBTITLE_SEGMENT_LENGTH_SECS: u64 = 30;
const HLS_SEGMENT_READY_WAIT: Duration = Duration::from_secs(2);
const HLS_SEGMENT_READY_POLL_INTERVAL: Duration = Duration::from_millis(100);
const TICKS_PER_MILLISECOND: u64 = 10_000;
const HANDSHAKE_PROTOCOL_VERSION: u32 = 1;
const CLIENT_NOT_AUTHORIZED_CODE: &str = "CLIENT_NOT_AUTHORIZED";
/// Lets a waiting client ask the handshake about its pending request.
const CLIENT_DEVICE_ID_HEADER_NAME: &str = "x-volt-client-device-id";
/// GraphQL fields an unapproved client may call.
const PUBLIC_GRAPHQL_FIELDS: [&str; 7] = [
    "requestClientAuthorization",
    "clientAuthorizationStatus",
    // Whoever holds an invite or password reset link proves it with the link's secret.
    "accountLink",
    "acceptInvite",
    "acceptInviteBrowser",
    "resetPasswordWithLink",
    "__typename",
];

#[derive(Clone)]
pub(crate) struct ApiState {
    schema: VoltSchema,
    pub(crate) app: Arc<App>,
    web_assets: Option<WebAssets>,
    pub(crate) quick_connect: Arc<crate::quick_connect_compat::QuickConnectRegistry>,
    pub(crate) sync_play: Arc<crate::sync_play_compat::SyncPlayHub>,
    pub(crate) remote: Arc<crate::remote::RemoteHub>,
}

#[derive(Debug, Clone)]
struct WebAppAssets {
    root_dir: PathBuf,
    index_path: PathBuf,
    /// The page for televisions, which picks a build their browser can run.
    television_index_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct WebAssets {
    player: WebAppAssets,
    admin: WebAppAssets,
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct WebsocketConnectionInitPayload {
    access_token: Option<String>,
    client_token: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct HlsSubtitleManifestQuery {
    segment_length: Option<u64>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct HlsSubtitleSegmentQuery {
    start_position_ticks: Option<u64>,
    end_position_ticks: Option<u64>,
    copy_timestamps: Option<bool>,
    add_vtt_time_map: Option<bool>,
}

#[derive(MergedObject, Default)]
pub struct QueryRoot(
    crate::backups::BackupsQuery,
    crate::books::BookQuery,
    crate::live_tv::LiveTvQuery,
    EventsQuery,
    IdentityQuery,
    crate::identity::links::AccountLinksQuery,
    crate::identity::single_sign_on::SingleSignOnQuery,
    ClientsQuery,
    crate::administration::AdministrationQuery,
    JobsQuery,
    LibraryQuery,
    PlaybackQuery,
    DevicesQuery,
    AuditQuery,
    OperationsQuery,
    SearchQuery,
    ArtifactsQuery,
    ArtworkQuery,
    PersonalizationQuery,
    RecommendationQuery,
    CollectionsQuery,
    PlaylistsQuery,
    crate::remote_access::RemoteAccessQuery,
    TitlesQuery,
    crate::updates::UpdatesQuery,
    crate::downloads::DownloadsQuery,
    crate::integrations::IntegrationsQuery,
    crate::plugins::PluginsQuery,
);

#[derive(MergedObject, Default)]
pub struct MutationRoot(
    crate::backups::BackupsMutation,
    crate::books::BookMutation,
    crate::live_tv::LiveTvMutation,
    crate::trailers::TrailersMutation,
    IdentityMutation,
    crate::identity::links::AccountLinksMutation,
    crate::identity::single_sign_on::SingleSignOnMutation,
    ClientsMutation,
    crate::administration::AdministrationMutation,
    JobsMutation,
    LibraryMutation,
    PlaybackMutation,
    DevicesMutation,
    PersonalizationMutation,
    RecommendationMutation,
    CollectionsMutation,
    PlaylistsMutation,
    ArtworkMutation,
    ArtifactsMutation,
    OperationsMutation,
    crate::remote_access::RemoteAccessMutation,
    TitlesMutation,
    crate::updates::UpdatesMutation,
    crate::downloads::DownloadsMutation,
    crate::integrations::IntegrationsMutation,
    crate::plugins::PluginsMutation,
);

#[derive(MergedSubscription, Default)]
pub struct SubscriptionRoot(
    EventsSubscription,
    JobsSubscription,
    ArtifactsSubscription,
    ArtworkSubscription,
    PersonalizationSubscription,
    PlaybackSubscription,
    CollectionsSubscription,
    PlaylistsSubscription,
    DevicesSubscription,
    IdentitySubscription,
    LibrarySubscription,
    OperationsSubscription,
);

pub type VoltSchema = Schema<QueryRoot, MutationRoot, SubscriptionRoot>;

pub fn build_schema(app: Arc<App>) -> VoltSchema {
    build_schema_with(
        app,
        crate::quick_connect_compat::QuickConnectRegistry::new(),
        crate::sync_play_compat::SyncPlayHub::new(),
    )
}

fn build_schema_with(
    app: Arc<App>,
    quick_connect: Arc<crate::quick_connect_compat::QuickConnectRegistry>,
    sync_play: Arc<crate::sync_play_compat::SyncPlayHub>,
) -> VoltSchema {
    Schema::build(
        QueryRoot::default(),
        MutationRoot::default(),
        SubscriptionRoot::default(),
    )
    .data(ApiContext { app: app.clone() })
    .data(RequestActor {
        actor: app.anonymous_actor(false),
    })
    .data(RequestAction {
        action: app.graphql_action_context(false),
    })
    .data(RequestMetadata::default())
    .data(RequestClient::default())
    .data(RequestCookies::default())
    .data(ResponseCookies::default())
    .data(quick_connect)
    .data(sync_play)
    .extension(crate::graphql_limits::RequestLimits)
    .extension(crate::television::TelevisionPlayerOnly)
    .finish()
}

/// Settings of the router that come from outside the app's own configuration.
#[derive(Debug, Clone)]
pub struct RouterOptions {
    pub cast: CastSettings,
    /// Where the server accepts plain HTTP. Chromecasts load video from here.
    pub listen: Option<SocketAddr>,
}

impl Default for RouterOptions {
    fn default() -> Self {
        Self {
            cast: CastSettings::from_env(),
            listen: None,
        }
    }
}

pub fn build_router(app: Arc<App>) -> Router {
    build_router_with(app, RouterOptions::default())
}

pub fn build_router_with(app: Arc<App>, options: RouterOptions) -> Router {
    let quick_connect = crate::quick_connect_compat::QuickConnectRegistry::new();
    let sync_play = crate::sync_play_compat::SyncPlayHub::new();
    let schema = build_schema_with(app.clone(), quick_connect.clone(), sync_play.clone());
    let cors = build_cors_layer(app.config());
    let web_assets = resolve_web_assets(app.config());
    match &web_assets {
        Some(assets) => {
            info!(
                "serving Volt player app from {} and admin app from {}",
                assets.player.root_dir.display(),
                assets.admin.root_dir.display()
            );
        }
        None => {
            info!(
                "Volt web app assets were not found; serving the API only"
            );
        }
    }
    let remote = crate::remote::RemoteHub::new(app.clone(), options.cast, options.listen);
    let state = ApiState {
        schema,
        app,
        remote,
        web_assets,
        quick_connect,
        sync_play,
    };
    // Volt data routes: only approved clients may reach them. GraphQL applies the
    // same rule per operation in `graphql_handler`; Jellyfin-compat routes keep
    // their own authentication for now.
    let client_gated = Router::new()
        .route(
            "/artwork/cache/{key}/{variant}",
            get(cached_artwork_handler),
        )
        .route(
            "/artwork/local/{kind}/{id}",
            get(local_video_artwork_handler),
        )
        .route(
            "/artwork/channel/{source_id}",
            get(channel_avatar_handler),
        )
        .route(
            "/artwork/person/{person_id}",
            get(crate::titles::routes::person_photo),
        )
        .route(
            "/artwork/title/{item_id}/{slot}",
            axum::routing::post(crate::titles::routes::upload_title_artwork).layer(
                axum::extract::DefaultBodyLimit::max(
                    crate::titles::routes::MAX_ARTWORK_UPLOAD_BYTES,
                ),
            ),
        )
        .route("/media/music/{ticket}/{asset}", get(crate::music::stream))
        .route("/media/books/{ticket}/{asset}", get(crate::books::file))
        .route(
            "/media/books/{ticket}/{asset}/inside/{*name}",
            get(crate::books::page),
        )
        .route(
            "/api/volt/backups/download/{ticket}",
            get(crate::backups::download).head(crate::backups::download),
        )
        .route(
            "/api/volt/backups/upload",
            axum::routing::post(crate::backups::upload),
        )
        .merge(
            Router::new()
                .route("/api/volt/plugins/inspect", axum::routing::post(crate::plugins::inspect))
                .route("/api/volt/plugins/install", axum::routing::post(crate::plugins::install))
                .layer(axum::extract::DefaultBodyLimit::max(crate::plugins::MAX_UPLOAD_BYTES)),
        )
        .route(
            "/media/live-tv/{ticket}/{file}",
            get(crate::live_tv::stream),
        )
        .route(
            "/media/trailers/{ticket}/trailer.mp4",
            get(crate::trailers::stream).head(crate::trailers::stream),
        )
        .route(
            "/media/downloads/{id}",
            axum::routing::delete(crate::downloads::release_handler),
        )
        .route(
            "/media/downloads/{id}/status",
            get(crate::downloads::status_handler),
        )
        .route(
            "/media/downloads/{id}/file",
            get(crate::downloads::file_handler).head(crate::downloads::file_handler),
        )
        .route(
            "/media/leases/{lease_id}/file",
            get(lease_file_get_handler).head(lease_file_head_handler),
        )
        .route(
            "/media/leases/{lease_id}/master.m3u8",
            get(hls_master_manifest_handler).head(hls_master_manifest_head_handler),
        )
        .route(
            "/media/leases/{lease_id}/variant.m3u8",
            get(hls_variant_manifest_handler).head(hls_variant_manifest_head_handler),
        )
        .route(
            "/media/leases/{lease_id}/native-vod.m3u8",
            get(hls_variant_manifest_handler).head(hls_variant_manifest_head_handler),
        )
        .route(
            "/media/leases/{lease_id}/segments/{segment_id}",
            get(hls_segment_handler).head(hls_segment_head_handler),
        )
        .route(
            "/media/leases/{lease_id}/subtitles/{stream_index}/subtitles.m3u8",
            get(hls_subtitle_manifest_handler),
        )
        .route(
            "/media/leases/{lease_id}/subtitles/{stream_index}/stream.vtt",
            get(lease_subtitle_handler),
        )
        .route(
            "/media/leases/{lease_id}/subtitles/{stream_index}",
            get(lease_subtitle_handler),
        )
        .route(
            "/artifacts/subtitles/{media_source_id}/{stream_index}/stream.vtt",
            get(subtitle_artifact_handler),
        )
        .route(
            "/artwork/items/{item_id}/primary",
            get(primary_artwork_handler)
                .head(primary_artwork_head_handler)
                .put(primary_artwork_put_handler)
                .delete(primary_artwork_delete_handler),
        )
        .route(
            "/artifacts/trickplay/{media_source_id}/{width}/{tile_name}",
            get(trickplay_artifact_tile_handler).head(trickplay_artifact_tile_head_handler),
        )
        .route(
            "/api/volt/remote/targets",
            get(crate::remote::targets_handler),
        )
        .route(
            "/api/volt/remote/targets/{target_id}/play",
            post(crate::remote::play_handler),
        )
        .route(
            "/api/volt/remote/targets/{target_id}/command",
            post(crate::remote::command_handler),
        )
        .merge(crate::notifications::routes())
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_authorized_client,
        ));
    let router = Router::new()
        .route("/", get(root_redirect_handler))
        .route("/player", get(player_root_redirect_handler))
        .route("/admin", get(admin_root_redirect_handler))
        .route("/graphql", get(graphql_ws_handler).post(graphql_handler))
        .route("/health", get(health_handler))
        .route("/api/volt/handshake", get(handshake_handler))
        .route(
            "/api/volt/remote-check/{code}",
            get(crate::remote_access::probe_handler),
        )
        .merge(crate::jellyfin_compat_routes::router().route_layer(
            middleware::from_fn_with_state(state.clone(), crate::items_compat::music::answer),
        ))
        .merge(client_gated)
        .merge(crate::notifications::feed_route())
        .route("/metrics", get(metrics_handler))
        .route("/operations", get(operations_compat_redirect_handler))
        .route("/playground", get(graphql_playground));
    let router = if state.web_assets.is_some() {
        router.fallback(get(web_fallback_handler).head(web_fallback_handler))
    } else {
        router
    };
    let common_layers = |router: Router<ApiState>| {
        router
            .layer(middleware::from_fn_with_state(
                state.clone(),
                measure_upload,
            ))
            .layer(middleware::from_fn(promote_jellyfin_query_token))
            .layer(middleware::from_fn_with_state(
                state.clone(),
                crate::remote_access::note_visit,
            ))
            .layer(middleware::from_fn(classify_proxied_peer))
            .layer(middleware::from_fn(harden_response_headers))
    };
    common_layers(router)
        .layer(cors)
        // These have CORS rules of their own, so they join outside that layer.
        .merge(common_layers(receiver_router(&state)))
        .with_state(state)
}

/// Streams for AirPlay and Chromecast screens, which fetch the video themselves and
/// have no Volt sign-in. The lease id is the key: see
/// [`App::lease_allows_receiver`]. Everything else about a lease (permissions,
/// expiry, revoked sessions) is checked by the handlers, as on `/media/leases`.
fn receiver_router(state: &ApiState) -> Router<ApiState> {
    Router::new()
        .route(
            "/media/receivers/{lease_id}/file",
            get(lease_file_get_handler).head(lease_file_head_handler),
        )
        .route(
            "/media/receivers/{lease_id}/master.m3u8",
            get(hls_master_manifest_handler).head(hls_master_manifest_head_handler),
        )
        .route(
            "/media/receivers/{lease_id}/variant.m3u8",
            get(hls_variant_manifest_handler).head(hls_variant_manifest_head_handler),
        )
        .route(
            "/media/receivers/{lease_id}/native-vod.m3u8",
            get(hls_variant_manifest_handler).head(hls_variant_manifest_head_handler),
        )
        .route(
            "/media/receivers/{lease_id}/segments/{segment_id}",
            get(hls_segment_handler).head(hls_segment_head_handler),
        )
        .route(
            "/media/receivers/{lease_id}/subtitles/{stream_index}/subtitles.m3u8",
            get(hls_subtitle_manifest_handler),
        )
        .route(
            "/media/receivers/{lease_id}/subtitles/{stream_index}/stream.vtt",
            get(lease_subtitle_handler),
        )
        .route(
            "/media/receivers/{lease_id}/subtitles/{stream_index}",
            get(lease_subtitle_handler),
        )
        .route(
            "/media/receivers/{lease_id}/artwork/{key}/{variant}",
            get(receiver_artwork_handler),
        )
        .layer(middleware::from_fn_with_state(state.clone(), require_receiver_lease))
}

async fn require_receiver_lease(
    State(state): State<ApiState>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    // The page a Chromecast plays from is on google.com and sends no credentials. A
    // Volt web app on another address does send them, which rules out the wildcard.
    let origin = request
        .headers()
        .get(axum::http::header::ORIGIN)
        .filter(|origin| {
            let allowed = &state.app.config().web_allowed_origins;
            allowed.iter().any(|known| known.as_bytes() == origin.as_bytes())
        })
        .cloned();
    let lease = request
        .uri()
        .path()
        .strip_prefix("/media/receivers/")
        .and_then(|path| path.split('/').next())
        .and_then(|lease| lease.parse::<StreamLeaseId>().ok());
    let mut response = if request.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else if lease.is_some_and(|lease| state.app.lease_allows_receiver(&lease)) {
        next.run(request).await
    } else {
        StatusCode::NOT_FOUND.into_response()
    };
    let headers = response.headers_mut();
    if let Some(origin) = origin {
        headers.insert("access-control-allow-origin", origin);
        headers.insert(
            "access-control-allow-credentials",
            HeaderValue::from_static("true"),
        );
    } else {
        headers.insert("access-control-allow-origin", HeaderValue::from_static("*"));
    }
    for (name, value) in [
        ("vary", "Origin"),
        ("access-control-allow-methods", "GET, HEAD, OPTIONS"),
        ("access-control-allow-headers", "Range, Content-Type, Accept-Encoding"),
        (
            "access-control-expose-headers",
            "Accept-Ranges, Content-Length, Content-Range, Content-Type",
        ),
    ] {
        headers.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
    }
    response
}

async fn receiver_artwork_handler(
    state: State<ApiState>,
    AxumPath((_, key, variant)): AxumPath<(String, String, String)>,
) -> Response {
    cached_artwork_handler(state, AxumPath((key, variant))).await
}

async fn harden_response_headers(request: axum::extract::Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    crate::page_security::harden(response.headers_mut());
    response
}

/// A peer on this computer or the home network that forwards a request for someone
/// else is a reverse proxy, not that person. Every handler classifies requests by the
/// socket peer, so replace a proxied peer before any handler sees it: the proxy's own
/// appended `X-Forwarded-For`/`X-Real-IP` address when it is not loopback, otherwise
/// an unspecified address. Either way the request never counts as coming from the server
/// computer, and counts as away from home unless the reported address is private.
async fn classify_proxied_peer(mut request: axum::extract::Request, next: Next) -> Response {
    // Tests supply the peer through `MockConnectInfo`, which the extractor
    // falls back to when no real connection info is present.
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0)
        .or_else(|| {
            request
                .extensions()
                .get::<axum::extract::connect_info::MockConnectInfo<SocketAddr>>()
                .map(|info| info.0)
        });
    if let Some(peer) = peer
        && !is_away_from_home(peer)
        && let Some(forwarded) = forwarded_client_ip(request.headers())
    {
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(forwarded, peer.port())));
    }
    next.run(request).await
}

/// The client address a loopback proxy reports, or `None` when the request was
/// not forwarded. Never returns a loopback address.
pub(crate) fn forwarded_client_ip(headers: &HeaderMap) -> Option<std::net::IpAddr> {
    let forwarded = ["forwarded", "x-forwarded-for", "x-real-ip"]
        .iter()
        .any(|name| headers.contains_key(*name));
    if !forwarded {
        return None;
    }
    let reported = headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit(',').next())
        .or_else(|| headers.get("x-real-ip").and_then(|value| value.to_str().ok()))
        .and_then(|value| value.trim().parse::<std::net::IpAddr>().ok())
        // `::ffff:127.0.0.1` is loopback too, and must not pass as this computer.
        .map(|ip| ip.to_canonical())
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified());
    Some(reported.unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED)))
}

/// Why [`serve`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeOutcome {
    Stopped,
    /// The caller should open the data again and serve once more.
    Restart,
}

/// How long open streams may hold up a restart.
const RESTART_GRACE: Duration = Duration::from_secs(10);
/// How long they may hold up a stop. Docker ends a server that takes over 10 seconds,
/// and the database still has to be closed by then.
const STOP_GRACE: Duration = Duration::from_secs(4);

pub async fn serve(app: Arc<App>, listen: SocketAddr) -> Result<ServeOutcome> {
    app.remote_access_service().set_http_address(listen);
    app.set_http_port(listen.port());
    let router = build_router_with(
        app.clone(),
        RouterOptions {
            listen: Some(listen),
            ..RouterOptions::default()
        },
    );
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let background_tasks = app.spawn_server_background_tasks(shutdown_rx.clone());
    let listener = tokio::net::TcpListener::bind(listen).await?;
    info!("volt API listening on http://{listen}");
    let https = tokio::spawn(crate::https::serve(app.clone(), router.clone(), shutdown_rx));
    let restarting = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shutdown_signal = {
        let shutdown_tx = shutdown_tx.clone();
        let app = app.clone();
        let restarting = Arc::clone(&restarting);
        async move {
            tokio::select! {
                _ = wait_for_server_shutdown() => {}
                _ = app.restart_requested() => {
                    restarting.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            let _ = shutdown_tx.send(true);
        }
    };

    let server = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal)
    .into_future();
    let mut stopping = shutdown_tx.subscribe();
    let deadline = async {
        let _ = stopping.wait_for(|stopping| *stopping).await;
        let restarts = restarting.load(std::sync::atomic::Ordering::Relaxed);
        tokio::time::sleep(if restarts { RESTART_GRACE } else { STOP_GRACE }).await;
    };
    let result = tokio::select! {
        result = server => result,
        _ = deadline => {
            warn!("closing streams that are still open, to stop the server");
            Ok(())
        }
    };
    let _ = shutdown_tx.send(true);
    // It got the same signal, so it has had its time as well.
    let https_stop = https.abort_handle();
    if tokio::time::timeout(Duration::from_secs(1), https).await.is_err() {
        https_stop.abort();
    }
    result?;
    if !restarting.load(std::sync::atomic::Ordering::Relaxed) {
        background_tasks.wait().await;
        let _ = tokio::time::timeout(STOP_GRACE, app.close_datastore()).await;
        info!("the server has stopped");
        return Ok(ServeOutcome::Stopped);
    }
    info!("restarting the server");
    let close = async {
        if tokio::time::timeout(RESTART_GRACE, background_tasks.wait())
            .await
            .is_err()
        {
            warn!("some background work did not stop in time for the restart");
        }
        if tokio::time::timeout(RESTART_GRACE, app.close_datastore())
            .await
            .is_err()
        {
            warn!("the database was still in use when the restart began");
        }
    };
    tokio::pin!(close);
    tokio::select! {
        _ = &mut close => Ok(ServeOutcome::Restart),
        // Someone stopped the server while it was restarting.
        _ = wait_for_server_shutdown() => {
            close.await;
            Ok(ServeOutcome::Stopped)
        }
    }
}

async fn wait_for_server_shutdown() {
    #[cfg(windows)]
    if let Ok(mut ctrl_break) = tokio::signal::windows::ctrl_break() {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = ctrl_break.recv() => {},
        }
        return;
    }
    // Docker, systemd and a computer that shuts down all ask with SIGTERM.
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn graphql_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    request: GraphQLRequest,
) -> Response {
    let started_at = Instant::now();
    let request_is_remote = is_remote_request(peer_addr);
    let is_https = is_https_request(&headers);
    let display = request_display(&headers);
    let request_cookies = RequestCookies::new(parse_cookies(&headers));
    let response_cookies = ResponseCookies::default();
    let request = request.into_inner();
    let request_client = resolve_request_client(&state.app, &headers, peer_addr);
    if !graphql_request_within_limits(&request) {
        return finish_tracked_request(
            &state.app,
            RouteGroup::Graphql,
            started_at,
            (
                StatusCode::BAD_REQUEST,
                "GraphQL operation repeats an expensive field or selects too many fields",
            )
                .into_response(),
            false,
        );
    }
    if request_client.client.is_none() && !graphql_request_is_public(&request) {
        return finish_tracked_request(
            &state.app,
            RouteGroup::Graphql,
            started_at,
            client_not_authorized_response(),
            false,
        );
    }
    // GraphQL enforces client approval per operation above, and a denied client
    // must still be able to ask for approval again.
    let actor = match account_actor(
        &state.app,
        &headers,
        is_away_from_home(peer_addr),
    ) {
        Ok(actor) => actor,
        Err(response) => {
            return finish_tracked_request(
                &state.app,
                RouteGroup::Graphql,
                started_at,
                response,
                false,
            );
        }
    };
    let action = state
        .app
        .graphql_action_context(request_is_remote)
        .from_address(peer_addr.ip());

    let graphql_response = state
        .schema
        .execute(
            request
                .data(RequestActor { actor })
                .data(RequestAction { action })
                .data(RequestMetadata { is_https })
                .data(display)
                .data(request_client)
                .data(request_cookies)
                .data(response_cookies.clone()),
        )
        .await;
    let execution_error = !graphql_response.errors.is_empty();
    let mut response = GraphQLResponse::from(graphql_response).into_response();
    append_response_cookies(&mut response, response_cookies.take());
    finish_tracked_request(
        &state.app,
        RouteGroup::Graphql,
        started_at,
        response,
        execution_error,
    )
}

/// A page for developers that loads its scripts from other sites, so it opens only on
/// the server computer itself.
async fn graphql_playground(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if is_remote_request(peer_addr) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let started_at = Instant::now();
    let response = Html(playground_source(
        GraphQLPlaygroundConfig::new("/graphql").subscription_endpoint("/graphql"),
    ))
    .into_response();
    finish_tracked_request(
        &state.app,
        RouteGroup::Playground,
        started_at,
        response,
        false,
    )
}

async fn health_handler(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    let started_at = Instant::now();
    let health = state.app.health();
    // Unauthorised callers learn only that the server is up: no names or paths.
    let response = if approved_client_for_headers(&state.app, &headers).is_some() {
        format!(
            "status={} datastore={}",
            health.status, health.datastore_location
        )
    } else {
        format!("status={}", health.status)
    }
    .into_response();
    finish_tracked_request(&state.app, RouteGroup::Health, started_at, response, false)
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct HandshakeQuery {
    client_device_id: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct HandshakeResponse {
    product: &'static str,
    protocol: u32,
    client_authorization: &'static str,
    owner_setup_required: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    server_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    server_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
}

/// Public probe: confirms this is a Volt server and reports this client's
/// authorization state. Identity details are only included for approved clients.
async fn handshake_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Query(query): Query<HandshakeQuery>,
) -> Response {
    let token_client = presented_client_token(&headers).and_then(|token| {
        state
            .app
            .client_for_token(&token)
            .inspect_err(|error| warn!(%error, "failed to resolve client token"))
            .ok()
            .flatten()
    });
    let known_client = match token_client {
        Some(client) => Some(client),
        None => query
            .client_device_id
            .or_else(|| header_token(&headers, CLIENT_DEVICE_ID_HEADER_NAME))
            .filter(|client_device_id| !client_device_id.trim().is_empty())
            .and_then(|client_device_id| {
                state
                    .app
                    .client_for_device_id(&client_device_id)
                    .ok()
                    .flatten()
            })
            // Approval without the token still requires the client to fetch it.
            .filter(|client| client.state != ClientAuthorizationState::Approved),
    };
    let approved = known_client
        .as_ref()
        .is_some_and(|client| client.state == ClientAuthorizationState::Approved);
    let client_authorization = match known_client.as_ref().map(|client| client.state) {
        None => "required",
        Some(ClientAuthorizationState::Approved) => "approved",
        Some(ClientAuthorizationState::Pending) => "pending",
        Some(ClientAuthorizationState::Denied | ClientAuthorizationState::Revoked) => "denied",
    };
    let identity = if approved {
        match state.app.server_identity() {
            Ok(identity) => Some(identity),
            Err(error) => {
                warn!(%error, "failed to load server identity for handshake");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    } else {
        None
    };
    let body = HandshakeResponse {
        product: "volt",
        protocol: HANDSHAKE_PROTOCOL_VERSION,
        client_authorization,
        // An unclaimed server says so to every client: nobody could approve one yet,
        // and only this computer can create the owner.
        owner_setup_required: identity
            .as_ref()
            .map(|identity| identity.owner_setup_required)
            .or_else(|| {
                state
                    .app
                    .owner_bootstrap_allowed()
                    .is_ok_and(|unclaimed| unclaimed)
                    .then_some(true)
            }),
        server_id: identity.as_ref().map(|identity| identity.id.clone()),
        server_name: identity.as_ref().map(|identity| identity.name.clone()),
        version: identity.map(|identity| identity.version),
    };
    (
        StatusCode::OK,
        [(CACHE_CONTROL, "no-store")],
        axum::Json(body),
    )
        .into_response()
}

async fn graphql_ws_handler(
    State(state): State<ApiState>,
    protocol: GraphQLProtocol,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    upgrade: WebSocketUpgrade,
) -> Response {
    use async_graphql::futures_util::{SinkExt, StreamExt};
    let started_at = Instant::now();
    let request_is_remote = is_remote_request(peer_addr);
    let action = state
        .app
        .graphql_action_context(request_is_remote)
        .from_address(peer_addr.ip());
    let schema = state.schema.clone();
    let app = state.app.clone();
    let is_https = is_https_request(&headers);
    let request_cookies = RequestCookies::new(parse_cookies(&headers));
    let headers_for_init = headers.clone();
    let mut data = Data::default();
    data.insert(RequestAction { action });
    data.insert(RequestMetadata { is_https });
    data.insert(request_display(&headers));
    data.insert(request_cookies);
    data.insert(ResponseCookies::default());

    finish_tracked_request(
        &state.app,
        RouteGroup::Graphql,
        started_at,
        upgrade
            .protocols(ALL_WEBSOCKET_PROTOCOLS)
            .on_upgrade(move |stream| async move {
                // A socket can outlive client approval, a login session or a role
                // change. Revalidate before accepting operations and delivering data.
                let restarting_app = app.clone();
                let authorization = Arc::new(parking_lot::Mutex::new(None));
                let incoming_authorization = authorization.clone();
                let outgoing_authorization = authorization.clone();
                let incoming_app = app.clone();
                let outgoing_app = app.clone();
                let incoming_headers = headers_for_init.clone();
                let outgoing_headers = headers_for_init.clone();
                let (sink, input) = stream.split();
                let input = input.map(move |message| {
                    validate_socket_authorization(
                        &incoming_app,
                        &incoming_headers,
                        &incoming_authorization.lock(),
                        peer_addr,
                    )?;
                    message
                });
                let sink = sink.with(move |message| {
                    let result = validate_socket_authorization(
                        &outgoing_app,
                        &outgoing_headers,
                        &outgoing_authorization.lock(),
                        peer_addr,
                    )
                    .map(|()| message);
                    std::future::ready(result)
                });
                let socket = GraphQLWebSocket::new_with_pair(sink, input, schema, protocol)
                    .with_data(data)
                    .on_connection_init(move |payload| {
                        let app = app.clone();
                        let headers = headers_for_init.clone();
                        async move {
                            let request_client =
                                authorized_socket_client(&app, &headers, &payload, peer_addr)?;
                            let actor = authenticated_socket_actor(
                                &app,
                                &headers,
                                payload.clone(),
                                is_away_from_home(peer_addr),
                            )?;
                            *authorization.lock() = Some((payload, actor.clone()));
                            let mut data = Data::default();
                            data.insert(RequestActor { actor });
                            data.insert(request_client);
                            Ok(data)
                        }
                    })
                    .serve();
                // A restart closes the data this socket reads. Closing the socket makes
                // the client connect to the new one.
                tokio::select! {
                    _ = socket => {}
                    _ = restarting_app.restart_requested() => {}
                }
            })
            .into_response(),
        false,
    )
}

async fn metrics_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if !state.app.config().metrics_export_enabled {
        return StatusCode::NOT_FOUND.into_response();
    }

    let is_loopback = peer_addr.ip().is_loopback();
    let authorized = is_loopback
        || state
            .app
            .config()
            .metrics_export_bearer_token
            .as_deref()
            .zip(bearer_token(&headers))
            .is_some_and(|(expected, actual)| expected.as_bytes().ct_eq(actual.as_bytes()).into());

    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        state.app.prometheus_metrics(),
    )
        .into_response()
}

async fn root_redirect_handler() -> impl IntoResponse {
    Redirect::temporary("/player/")
}

async fn player_root_redirect_handler() -> impl IntoResponse {
    Redirect::temporary("/player/")
}

async fn admin_root_redirect_handler() -> impl IntoResponse {
    Redirect::temporary("/admin/operations")
}

async fn operations_compat_redirect_handler() -> impl IntoResponse {
    Redirect::temporary("/admin/operations")
}

async fn web_fallback_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    uri: Uri,
    method: Method,
) -> Response {
    if uri.path().starts_with("/admin/")
        && (request_display(&headers).television
            || approved_client_for_headers(&state.app, &headers)
                .is_some_and(|client| crate::television::television_platform(&client.platform)))
    {
        return (StatusCode::FORBIDDEN, Html("<!doctype html><meta name=viewport content='width=device-width,initial-scale=1'><title>VOLT</title><body style='background:#071016;color:#edf7f6;font:24px system-ui;padding:8vw'><h1>Watch on your TV</h1><p>Server settings are available on a phone or computer.</p><a href='/player/' style='color:#73cbc9'>Back to VOLT</a></body>")).into_response();
    }
    let Some(web_assets) = state.web_assets.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !matches!(method, Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let head_only = method == Method::HEAD;
    let path = uri.path();
    let Some((app_assets, relative_path)) = resolve_web_asset_request(web_assets, path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(relative_path) = sanitize_web_asset_path(relative_path) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let requested_path = app_assets.root_dir.join(&relative_path);
    let wants_file = path != "/" && path_has_extension(path);
    let content_type = mime_guess::from_path(&requested_path)
        .first_or_octet_stream()
        .essence_str()
        .to_string();

    if content_type == "text/html" && requested_path.is_file() {
        let television = app_assets.television_index_path.as_ref() == Some(&requested_path);
        return serve_page(&requested_path, head_only, television).await;
    }

    if wants_file {
        return serve_static_asset(requested_path, head_only, content_type).await;
    }

    if requested_path.is_file() {
        return serve_static_asset(requested_path, head_only, content_type).await;
    }

    match app_assets
        .television_index_path
        .as_ref()
        .filter(|_| request_display(&headers).television)
    {
        Some(page) => serve_page(page, head_only, true).await,
        None => serve_page(&app_assets.index_path, head_only, false).await,
    }
}

async fn lease_file_get_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(lease_id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    lease_file_response(state, lease_id, headers, false, is_away_from_home(peer_addr)).await
}

async fn lease_file_head_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(lease_id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    lease_file_response(state, lease_id, headers, true, is_away_from_home(peer_addr)).await
}

async fn lease_file_response(
    state: ApiState,
    lease_id: String,
    headers: HeaderMap,
    head_only: bool,
    request_is_remote: bool,
) -> Response {
    let Ok(lease_id) = lease_id.parse::<StreamLeaseId>() else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    let access = match state.app.lease_file_access(&lease_id, request_is_remote) {
        Ok(access) => access,
        Err(LeaseAccessError::Unknown | LeaseAccessError::WrongScope) => {
            return StatusCode::NOT_FOUND.into_response();
        }
        Err(LeaseAccessError::Expired) => return StatusCode::GONE.into_response(),
        Err(LeaseAccessError::WorkerStarting) => {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        Err(LeaseAccessError::SessionFailed(_)) => {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    let metadata = match tokio::fs::metadata(&access.path).await {
        Ok(metadata) => metadata,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let total_length = metadata.len();
    if total_length == 0 {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::OK;
        let headers = response.headers_mut();
        let _ = insert_header(headers, CONTENT_TYPE, &access.mime_type);
        let _ = insert_header(headers, ACCEPT_RANGES, "bytes");
        let _ = insert_header(headers, CONTENT_LENGTH, "0");
        let _ = insert_header(headers, CONTENT_DISPOSITION, "inline");
        return response;
    }
    let Some(range) = parse_byte_range(headers.get(RANGE), total_length) else {
        return range_not_satisfiable_response(total_length);
    };
    let range = range.unwrap_or(ByteRange {
        start: 0,
        end: total_length.saturating_sub(1),
    });
    let content_length = range.end.saturating_sub(range.start).saturating_add(1);
    let partial = range.start != 0 || range.end.saturating_add(1) != total_length;

    let mut response = if head_only {
        Response::new(Body::empty())
    } else {
        let file = match tokio::fs::File::open(&access.path).await {
            Ok(file) => file,
            Err(_) => return StatusCode::NOT_FOUND.into_response(),
        };
        let mut file = file;
        if file.seek(SeekFrom::Start(range.start)).await.is_err() {
            return StatusCode::NOT_FOUND.into_response();
        }
        let stream = ReaderStream::new(file.take(content_length));
        Response::new(Body::from_stream(stream))
    };

    *response.status_mut() = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let headers = response.headers_mut();
    let _ = insert_header(headers, CONTENT_TYPE, &access.mime_type);
    let _ = insert_header(headers, ACCEPT_RANGES, "bytes");
    let _ = insert_header(headers, CONTENT_LENGTH, &content_length.to_string());
    let _ = insert_header(headers, CONTENT_DISPOSITION, "inline");
    if partial {
        let _ = insert_header(
            headers,
            CONTENT_RANGE,
            &format!("bytes {}-{}/{}", range.start, range.end, total_length),
        );
    }
    response
}

#[derive(Default, serde::Deserialize)]
struct HlsMasterQuery {
    /// `off` leaves text subtitles out, for players that get them separately.
    subtitles: Option<String>,
}

async fn hls_master_manifest_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(lease_id): AxumPath<String>,
    Query(query): Query<HlsMasterQuery>,
) -> Response {
    hls_master_manifest_response(state, lease_id, query, false, is_away_from_home(peer_addr)).await
}

async fn hls_master_manifest_head_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(lease_id): AxumPath<String>,
    Query(query): Query<HlsMasterQuery>,
) -> Response {
    hls_master_manifest_response(state, lease_id, query, true, is_away_from_home(peer_addr)).await
}

async fn hls_master_manifest_response(
    state: ApiState,
    lease_id: String,
    query: HlsMasterQuery,
    head_only: bool,
    request_is_remote: bool,
) -> Response {
    let mut access = match resolve_hls_manifest(&state.app, &lease_id, request_is_remote).await {
        Ok(access) => access,
        Err(response) => return response,
    };
    if query.subtitles.as_deref() == Some("off") {
        access.subtitle_renditions.clear();
    }

    let bandwidth = access.bitrate_bps.unwrap_or(8_000_000);
    let mut attributes = vec![
        format!("BANDWIDTH={bandwidth}"),
        format!("AVERAGE-BANDWIDTH={bandwidth}"),
    ];
    if !access.codecs.is_empty() {
        attributes.push(format!("CODECS=\"{}\"", access.codecs.join(",")));
    }
    if let (Some(width), Some(height)) = (access.width, access.height) {
        attributes.push(format!("RESOLUTION={width}x{height}"));
    }
    if let Some(frame_rate) = access
        .frame_rate
        .filter(|frame_rate| frame_rate.is_finite() && *frame_rate > 0.0)
    {
        attributes.push(format!("FRAME-RATE={frame_rate:.3}"));
    }
    if let Some(video_range) = access.video_range.as_deref() {
        attributes.push(format!("VIDEO-RANGE={video_range}"));
    }
    if let Some(supplemental_codecs) = access.supplemental_codecs.as_deref() {
        attributes.push(format!(
            "SUPPLEMENTAL-CODECS=\"{}\"",
            hls_quote_attribute(supplemental_codecs)
        ));
    }
    if !access.subtitle_renditions.is_empty() {
        attributes.push("SUBTITLES=\"subs\"".to_string());
    }
    // Unless told otherwise, Apple's player offers closed captions that may not exist.
    if query.subtitles.as_deref() == Some("off") {
        attributes.push("CLOSED-CAPTIONS=NONE".to_string());
    }

    let mut manifest_lines = vec!["#EXTM3U".to_string(), "#EXT-X-VERSION:7".to_string()];
    manifest_lines.extend(
        access
            .subtitle_renditions
            .iter()
            .map(hls_subtitle_media_line),
    );
    manifest_lines.push(format!("#EXT-X-STREAM-INF:{}", attributes.join(",")));
    manifest_lines.push(
        if access.native_vod {
            "native-vod.m3u8"
        } else {
            "variant.m3u8"
        }
        .to_string(),
    );
    let manifest = format!("{}\n", manifest_lines.join("\n"));
    let mut response = if head_only {
        Response::new(Body::empty())
    } else {
        Response::new(Body::from(manifest.clone()))
    };
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    let _ = insert_header(headers, CONTENT_TYPE, "application/vnd.apple.mpegurl");
    let _ = insert_header(headers, CONTENT_LENGTH, &manifest.len().to_string());
    response
}

fn hls_subtitle_media_line(rendition: &HlsSubtitleRendition) -> String {
    format!(
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"{}\",DEFAULT={},FORCED={},AUTOSELECT=YES,URI=\"subtitles/{}/subtitles.m3u8?SegmentLength={}\",LANGUAGE=\"{}\"",
        hls_quote_attribute(&rendition.name),
        hls_yes_no(rendition.is_default),
        hls_yes_no(rendition.is_forced),
        rendition.stream_index,
        DEFAULT_HLS_SUBTITLE_SEGMENT_LENGTH_SECS,
        hls_quote_attribute(&rendition.language),
    )
}

fn hls_yes_no(value: bool) -> &'static str {
    if value { "YES" } else { "NO" }
}

fn hls_quote_attribute(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            _ => quoted.push(character),
        }
    }
    quoted
}

async fn hls_variant_manifest_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(lease_id): AxumPath<String>,
    Query(query): Query<HlsReloadQuery>,
) -> Response {
    hls_variant_manifest_response(state, lease_id, query, false, is_away_from_home(peer_addr)).await
}

async fn hls_variant_manifest_head_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(lease_id): AxumPath<String>,
    Query(query): Query<HlsReloadQuery>,
) -> Response {
    hls_variant_manifest_response(state, lease_id, query, true, is_away_from_home(peer_addr)).await
}

#[derive(Default, serde::Deserialize)]
struct HlsReloadQuery {
    #[serde(rename = "_HLS_msn")]
    msn: Option<String>,
    #[serde(rename = "_HLS_part")]
    part: Option<String>,
}

enum PlaylistReload {
    Ordinary,
    Available,
    Wait(Duration),
}

fn playlist_reload(contents: &str, query: &HlsReloadQuery) -> Result<PlaylistReload, StatusCode> {
    if !contents
        .lines()
        .any(|line| line == "#EXT-X-PLAYLIST-TYPE:EVENT")
    {
        return Ok(PlaylistReload::Ordinary);
    }
    if contents.lines().any(|line| line == "#EXT-X-ENDLIST") {
        return Ok(PlaylistReload::Available);
    }
    // This worker publishes whole segments only.
    if query.part.is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let Some(raw_msn) = query.msn.as_deref() else {
        return Ok(PlaylistReload::Available);
    };
    if !raw_msn.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let msn = raw_msn
        .parse::<u64>()
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let first = contents
        .lines()
        .find_map(|line| line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:"))
        .unwrap_or("0")
        .parse::<u64>()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let count = contents
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .count() as u64;
    let next = first
        .checked_add(count)
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    if msn < next {
        return Ok(PlaylistReload::Available);
    }
    if msn > next.saturating_add(1) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let target = contents
        .lines()
        .find_map(|line| line.strip_prefix("#EXT-X-TARGETDURATION:"))
        .and_then(|seconds| seconds.parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(PlaylistReload::Wait(Duration::from_secs(
        target.saturating_mul(3).min(30),
    )))
}

async fn hls_variant_manifest_response(
    state: ApiState,
    lease_id: String,
    query: HlsReloadQuery,
    head_only: bool,
    request_is_remote: bool,
) -> Response {
    let access = match resolve_hls_manifest(&state.app, &lease_id, request_is_remote).await {
        Ok(access) => access,
        Err(response) => return response,
    };
    let manifest_path = access.work_directory.join("variant.m3u8");
    let started_at = Instant::now();
    let mut waited = false;
    let (contents, blocking) = loop {
        let contents = match tokio::fs::read_to_string(&manifest_path).await {
            Ok(contents) => contents,
            Err(_) => return StatusCode::NOT_FOUND.into_response(),
        };
        if access.native_vod {
            break (contents, false);
        }
        match playlist_reload(&contents, &query) {
            Ok(PlaylistReload::Ordinary) => break (contents, false),
            Ok(PlaylistReload::Available) => break (contents, true),
            Ok(PlaylistReload::Wait(limit)) if started_at.elapsed() < limit => {
                waited = true;
                // FFmpeg atomically replaces append-only EVENT playlists. Poll their size
                // so a slow encoder does not cause repeated reads of a full film's index.
                let size = contents.len() as u64;
                loop {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    match tokio::fs::metadata(&manifest_path).await {
                        Ok(metadata) if metadata.len() != size => break,
                        Ok(_) if started_at.elapsed() < limit => continue,
                        Ok(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
                        Err(_) => return StatusCode::NOT_FOUND.into_response(),
                    }
                }
            }
            Ok(PlaylistReload::Wait(_)) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
            Err(status) => return status.into_response(),
        }
    };
    if waited && let Err(response) = resolve_hls_lease(&state.app, &lease_id, request_is_remote) {
        return response;
    }
    let rewritten = match rewrite_hls_variant_manifest(&contents, blocking) {
        Ok(rewritten) => rewritten,
        Err(error) => {
            warn!(lease_id, %error, "refusing to serve invalid HLS variant manifest");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let length = rewritten.len();
    let mut response = if head_only {
        Response::new(Body::empty())
    } else {
        Response::new(Body::from(rewritten))
    };
    let headers = response.headers_mut();
    let _ = insert_header(headers, CONTENT_TYPE, "application/vnd.apple.mpegurl");
    let _ = insert_header(headers, CONTENT_LENGTH, &length.to_string());
    response
}

async fn hls_segment_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((lease_id, segment_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    hls_segment_response(state, lease_id, segment_id, headers, false, is_away_from_home(peer_addr)).await
}

async fn hls_segment_head_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((lease_id, segment_id)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    hls_segment_response(state, lease_id, segment_id, headers, true, is_away_from_home(peer_addr)).await
}

async fn hls_segment_response(
    state: ApiState,
    lease_id: String,
    segment_id: String,
    headers: HeaderMap,
    head_only: bool,
    request_is_remote: bool,
) -> Response {
    if !valid_segment_identity(&segment_id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let access = match resolve_hls_lease(&state.app, &lease_id, request_is_remote) {
        Ok(access) => access,
        Err(response) => return response,
    };
    let segment_path = if access.native_vod {
        let Ok(lease_id) = lease_id.parse::<StreamLeaseId>() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        match state
            .app
            .lease_native_vod_segment(&lease_id, request_is_remote, &segment_id)
            .await
        {
            Ok(path) => path,
            Err(error) => return map_lease_access_error(error),
        }
    } else {
        access.work_directory.join(segment_id)
    };
    serve_hls_segment_file(segment_path, headers, head_only).await
}

async fn hls_subtitle_manifest_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((lease_id, stream_index)): AxumPath<(String, u32)>,
    Query(query): Query<HlsSubtitleManifestQuery>,
) -> Response {
    let request_is_remote = is_away_from_home(peer_addr);
    let access = match resolve_hls_lease(&state.app, &lease_id, request_is_remote) {
        Ok(access) => access,
        Err(response) => return response,
    };
    if !access
        .subtitle_renditions
        .iter()
        .any(|rendition| rendition.stream_index == stream_index)
    {
        return StatusCode::NOT_FOUND.into_response();
    }

    let Some(segment_length_secs) = query
        .segment_length
        .or(Some(DEFAULT_HLS_SUBTITLE_SEGMENT_LENGTH_SECS))
        .filter(|segment_length_secs| *segment_length_secs > 0)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    (
        StatusCode::OK,
        [(CONTENT_TYPE, "application/vnd.apple.mpegurl")],
        hls_subtitle_manifest(access.runtime_ms, segment_length_secs),
    )
        .into_response()
}

fn hls_subtitle_manifest(runtime_ms: Option<u64>, segment_length_secs: u64) -> String {
    let segment_length_ms = segment_length_secs.saturating_mul(1000).max(1000);
    let duration_ms = runtime_ms
        .filter(|runtime_ms| *runtime_ms > 0)
        .unwrap_or(segment_length_ms);
    let mut lines = vec![
        "#EXTM3U".to_string(),
        format!("#EXT-X-TARGETDURATION:{segment_length_secs}"),
        "#EXT-X-VERSION:3".to_string(),
        "#EXT-X-MEDIA-SEQUENCE:0".to_string(),
        "#EXT-X-PLAYLIST-TYPE:VOD".to_string(),
    ];

    let mut position_ms = 0;
    while position_ms < duration_ms {
        let end_ms = position_ms
            .saturating_add(segment_length_ms)
            .min(duration_ms);
        let segment_duration_seconds = (end_ms - position_ms) as f64 / 1000.0;
        lines.push(format!("#EXTINF:{segment_duration_seconds:.3},"));
        lines.push(format!(
            "stream.vtt?CopyTimestamps=true&AddVttTimeMap=true&StartPositionTicks={}&EndPositionTicks={}",
            position_ms.saturating_mul(TICKS_PER_MILLISECOND),
            end_ms.saturating_mul(TICKS_PER_MILLISECOND),
        ));
        position_ms = end_ms;
    }
    lines.push("#EXT-X-ENDLIST".to_string());
    format!("{}\n", lines.join("\n"))
}

async fn lease_subtitle_handler(
    State(state): State<ApiState>,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((lease_id, stream_index)): AxumPath<(String, u32)>,
    Query(query): Query<HlsSubtitleSegmentQuery>,
) -> Response {
    let lease_id = match lease_id.parse::<StreamLeaseId>() {
        Ok(lease_id) => lease_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };

    let range_ms = match hls_subtitle_segment_range(&query) {
        Ok(range_ms) => range_ms,
        Err(status) => return status.into_response(),
    };

    match state.app.lease_subtitle_access(
        &lease_id,
        is_away_from_home(peer_addr),
        stream_index,
        range_ms,
        query.copy_timestamps.unwrap_or(false),
        query.add_vtt_time_map.unwrap_or(false),
    ) {
        Ok(access) => (
            StatusCode::OK,
            [(CONTENT_TYPE, access.content_type)],
            access.contents,
        )
            .into_response(),
        Err(error) => map_lease_access_error(error),
    }
}

fn hls_subtitle_segment_range(
    query: &HlsSubtitleSegmentQuery,
) -> Result<Option<std::ops::Range<u64>>, StatusCode> {
    match (query.start_position_ticks, query.end_position_ticks) {
        (None, None) => Ok(None),
        (Some(start_ticks), Some(end_ticks)) if end_ticks > start_ticks => Ok(Some(
            ticks_to_start_ms(start_ticks)..ticks_to_end_ms(end_ticks),
        )),
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

fn ticks_to_start_ms(ticks: u64) -> u64 {
    ticks / TICKS_PER_MILLISECOND
}

fn ticks_to_end_ms(ticks: u64) -> u64 {
    (ticks / TICKS_PER_MILLISECOND) + u64::from(ticks % TICKS_PER_MILLISECOND != 0)
}

async fn subtitle_artifact_handler(
    State(state): State<ApiState>,
    AxumPath((media_source_id, stream_index)): AxumPath<(String, u32)>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let media_source_id = match media_source_id.parse::<MediaSourceId>() {
        Ok(media_source_id) => media_source_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if bearer_token(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let actor = match request_actor(&state.app, &headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    match state
        .app
        .subtitle_artifact_vtt(&actor, media_source_id, stream_index)
    {
        Ok(Some(contents)) => (
            StatusCode::OK,
            [
                (CONTENT_TYPE, "text/vtt; charset=utf-8"),
                (CONTENT_DISPOSITION, "inline"),
            ],
            contents,
        )
            .into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => forbidden_response(error.to_string()),
    }
}

async fn primary_artwork_handler(
    State(state): State<ApiState>,
    AxumPath(item_id): AxumPath<String>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    primary_artwork_response(state, item_id, headers, peer_addr, false).await
}

async fn primary_artwork_head_handler(
    State(state): State<ApiState>,
    AxumPath(item_id): AxumPath<String>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    primary_artwork_response(state, item_id, headers, peer_addr, true).await
}

async fn primary_artwork_put_handler(
    State(state): State<ApiState>,
    AxumPath(item_id): AxumPath<String>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    if item_id.parse::<uuid::Uuid>().is_err() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if bearer_token(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(content_type) = request_content_type(&headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let actor = match request_actor(&state.app, &headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    match state
        .app
        .save_library_item_primary_image_bytes(&actor, &item_id, content_type, &body)
    {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => bad_request_or_forbidden_response(error.to_string()),
    }
}

async fn primary_artwork_delete_handler(
    State(state): State<ApiState>,
    AxumPath(item_id): AxumPath<String>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    if item_id.parse::<uuid::Uuid>().is_err() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if bearer_token(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let actor = match request_actor(&state.app, &headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    match state
        .app
        .delete_library_item_primary_image(&actor, &item_id)
    {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => forbidden_response(error.to_string()),
    }
}

async fn primary_artwork_response(
    state: ApiState,
    item_id: String,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    head_only: bool,
) -> Response {
    if item_id.parse::<uuid::Uuid>().is_err() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if bearer_token(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let actor = match request_actor(&state.app, &headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    match state.app.library_item_primary_image_asset(&actor, &item_id) {
        Ok(Some(asset)) if head_only => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::OK;
            let headers = response.headers_mut();
            let _ = insert_header(headers, CONTENT_TYPE, asset.content_type);
            let _ = insert_header(headers, CONTENT_LENGTH, &asset.contents.len().to_string());
            let _ = insert_header(
                headers,
                CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            );
            response
        }
        Ok(Some(asset)) => {
            let content_length = asset.contents.len().to_string();
            (
                StatusCode::OK,
                [
                    (CONTENT_TYPE, asset.content_type),
                    (CONTENT_LENGTH, &content_length),
                    (CACHE_CONTROL, "private, max-age=31536000, immutable"),
                ],
                asset.contents,
            )
                .into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => forbidden_response(error.to_string()),
    }
}

fn request_content_type(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn bad_request_or_forbidden_response(error: String) -> Response {
    if error.contains("incorrect ContentType") || error.contains("invalid base64 image data") {
        StatusCode::BAD_REQUEST.into_response()
    } else {
        forbidden_response(error)
    }
}

async fn trickplay_artifact_tile_handler(
    State(state): State<ApiState>,
    AxumPath((media_source_id, width, tile_name)): AxumPath<(String, u32, String)>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    trickplay_artifact_tile_response(
        state,
        media_source_id,
        width,
        tile_name,
        headers,
        peer_addr,
        false,
    )
    .await
}

async fn trickplay_artifact_tile_head_handler(
    State(state): State<ApiState>,
    AxumPath((media_source_id, width, tile_name)): AxumPath<(String, u32, String)>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    trickplay_artifact_tile_response(
        state,
        media_source_id,
        width,
        tile_name,
        headers,
        peer_addr,
        true,
    )
    .await
}

async fn trickplay_artifact_tile_response(
    state: ApiState,
    media_source_id: String,
    width: u32,
    tile_name: String,
    headers: HeaderMap,
    peer_addr: SocketAddr,
    head_only: bool,
) -> Response {
    if width == 0 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let media_source_id = match media_source_id.parse::<MediaSourceId>() {
        Ok(media_source_id) => media_source_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let Some(tile_index) = parse_trickplay_tile_name(&tile_name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if bearer_token(&headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let actor = match request_actor(&state.app, &headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    match state
        .app
        .trickplay_tile_path(&actor, "", Some(media_source_id), width, tile_index)
    {
        Ok(Some(path)) => serve_ranged_binary_file(path, "image/jpeg", headers, head_only).await,
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => forbidden_response(error.to_string()),
    }
}

fn parse_trickplay_tile_name(tile_name: &str) -> Option<u32> {
    tile_name.strip_suffix(".jpg")?.parse::<u32>().ok()
}

async fn resolve_hls_manifest(
    app: &Arc<App>,
    lease_id: &str,
    request_is_remote: bool,
) -> std::result::Result<volt_server_core::playback::service::HlsLeaseAccess, Response> {
    let lease_id = lease_id
        .parse::<StreamLeaseId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    app.lease_hls_manifest_access(&lease_id, request_is_remote)
        .await
        .map_err(map_lease_access_error)
}

fn resolve_hls_lease(
    app: &Arc<App>,
    lease_id: &str,
    request_is_remote: bool,
) -> std::result::Result<volt_server_core::playback::service::HlsLeaseAccess, Response> {
    let lease_id = lease_id
        .parse::<StreamLeaseId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    app.lease_hls_access(&lease_id, request_is_remote)
        .map_err(map_lease_access_error)
}

async fn serve_hls_segment_file(path: PathBuf, headers: HeaderMap, head_only: bool) -> Response {
    wait_for_hls_segment_file(&path).await;
    let content_type = if path.extension().is_some_and(|extension| extension == "ts") {
        "video/mp2t"
    } else {
        "video/mp4"
    };
    serve_ranged_binary_file(path, content_type, headers, head_only).await
}

async fn serve_ranged_binary_file(
    path: PathBuf,
    content_type: &'static str,
    headers: HeaderMap,
    head_only: bool,
) -> Response {
    let metadata = match tokio::fs::metadata(&path).await {
        Ok(metadata) => metadata,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let total_length = metadata.len();
    if total_length == 0 {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::OK;
        let headers = response.headers_mut();
        let _ = insert_header(headers, CONTENT_TYPE, content_type);
        let _ = insert_header(headers, ACCEPT_RANGES, "bytes");
        let _ = insert_header(headers, CONTENT_LENGTH, "0");
        return response;
    }
    let Some(range) = parse_byte_range(headers.get(RANGE), total_length) else {
        return range_not_satisfiable_response(total_length);
    };
    let range = range.unwrap_or(ByteRange {
        start: 0,
        end: total_length.saturating_sub(1),
    });
    let content_length = range.end.saturating_sub(range.start).saturating_add(1);
    let partial = range.start != 0 || range.end.saturating_add(1) != total_length;

    let mut response = if head_only {
        Response::new(Body::empty())
    } else {
        let file = match tokio::fs::File::open(&path).await {
            Ok(file) => file,
            Err(_) => return StatusCode::NOT_FOUND.into_response(),
        };
        let mut file = file;
        if file.seek(SeekFrom::Start(range.start)).await.is_err() {
            return StatusCode::NOT_FOUND.into_response();
        }
        let stream = ReaderStream::new(file.take(content_length));
        Response::new(Body::from_stream(stream))
    };
    *response.status_mut() = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let headers = response.headers_mut();
    let _ = insert_header(headers, CONTENT_TYPE, content_type);
    let _ = insert_header(headers, ACCEPT_RANGES, "bytes");
    let _ = insert_header(headers, CONTENT_LENGTH, &content_length.to_string());
    if partial {
        let _ = insert_header(
            headers,
            CONTENT_RANGE,
            &format!("bytes {}-{}/{}", range.start, range.end, total_length),
        );
    }
    response
}

async fn wait_for_hls_segment_file(path: &Path) {
    let started_at = tokio::time::Instant::now();
    loop {
        if let Ok(metadata) = tokio::fs::metadata(path).await
            && metadata.is_file()
            && hls_segment_file_is_ready(path, metadata.len()).await
        {
            return;
        }
        if started_at.elapsed() >= HLS_SEGMENT_READY_WAIT {
            return;
        }
        tokio::time::sleep(HLS_SEGMENT_READY_POLL_INTERVAL).await;
    }
}

async fn hls_segment_file_is_ready(path: &Path, current_len: u64) -> bool {
    let Some(next_segment_path) = next_hls_segment_path(path) else {
        return true;
    };
    if tokio::fs::metadata(next_segment_path)
        .await
        .is_ok_and(|metadata| metadata.is_file())
    {
        return true;
    }
    tokio::time::sleep(HLS_SEGMENT_READY_POLL_INTERVAL).await;
    tokio::fs::metadata(path)
        .await
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() == current_len)
}

fn next_hls_segment_path(path: &Path) -> Option<PathBuf> {
    let filename = path.file_name()?.to_str()?;
    let sequence = filename.strip_prefix("segment_")?.strip_suffix(".m4s")?;
    if sequence.is_empty() || !sequence.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    let width = sequence.len();
    let next_sequence = sequence.parse::<u64>().ok()?.checked_add(1)?;
    Some(path.with_file_name(format!("segment_{next_sequence:0width$}.m4s")))
}

async fn serve_page(path: &Path, head_only: bool, television: bool) -> Response {
    use crate::page_security::{Scripts, page_policy};
    let Ok(page) = tokio::fs::read_to_string(path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let scripts = if television { Scripts::OlderTelevision } else { Scripts::Modern };
    let policy = page_policy(&page, scripts);
    let length = page.len();
    let mut response = Response::new(if head_only { Body::empty() } else { Body::from(page) });
    let headers = response.headers_mut();
    let _ = insert_header(headers, CONTENT_TYPE, "text/html; charset=utf-8");
    let _ = insert_header(headers, CONTENT_LENGTH, &length.to_string());
    let _ = insert_header(headers, CACHE_CONTROL, "no-store");
    let _ = insert_header(headers, CONTENT_SECURITY_POLICY, &policy);
    response
}

async fn serve_static_asset(path: PathBuf, head_only: bool, content_type: String) -> Response {
    let metadata = match tokio::fs::metadata(&path).await {
        Ok(metadata) => metadata,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };

    let mut response = if head_only {
        Response::new(Body::empty())
    } else {
        let file = match tokio::fs::File::open(&path).await {
            Ok(file) => file,
            Err(_) => return StatusCode::NOT_FOUND.into_response(),
        };
        Response::new(Body::from_stream(ReaderStream::new(file)))
    };
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    let _ = insert_header(headers, CONTENT_TYPE, &content_type);
    let _ = insert_header(headers, CONTENT_LENGTH, &metadata.len().to_string());
    let cache_control = if content_type.starts_with("text/html") {
        "no-store"
    } else {
        "public, max-age=31536000, immutable"
    };
    let _ = insert_header(headers, CACHE_CONTROL, cache_control);
    response
}

fn resolve_web_assets(config: &AppConfig) -> Option<WebAssets> {
    web_asset_root_candidates(config)
        .into_iter()
        .find_map(resolve_web_assets_from_root)
        .or_else(resolve_split_dist_web_assets)
}

fn resolve_web_assets_from_root(root: PathBuf) -> Option<WebAssets> {
    Some(WebAssets {
        player: resolve_web_app_assets(root.join("player"))?,
        admin: resolve_web_app_assets(root.join("admin"))?,
    })
}

fn resolve_split_dist_web_assets() -> Option<WebAssets> {
    Some(WebAssets {
        player: resolve_web_app_assets(PathBuf::from("./client/apps/web/dist"))?,
        admin: resolve_web_app_assets(PathBuf::from("./client/apps/server-web/dist"))?,
    })
}

fn resolve_web_app_assets(root_dir: PathBuf) -> Option<WebAppAssets> {
    let index_path = root_dir.join("index.html");
    if !index_path.is_file() {
        return None;
    }
    let television_index_path = Some(root_dir.join("tv.html")).filter(|path| path.is_file());
    Some(WebAppAssets {
        root_dir,
        index_path,
        television_index_path,
    })
}

fn web_asset_root_candidates(config: &AppConfig) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = config.web_asset_dir.clone() {
        candidates.push(path);
    }
    if let Ok(current_exe) = std::env::current_exe()
        && let Some(exe_dir) = current_exe.parent()
    {
        candidates.push(exe_dir.join("resources").join("web"));
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join("resources").join("web"));
        }
    }
    candidates.push(PathBuf::from("./resources/web"));
    candidates
}

fn resolve_web_asset_request<'a>(
    web_assets: &'a WebAssets,
    path: &'a str,
) -> Option<(&'a WebAppAssets, &'a str)> {
    path.strip_prefix("/player/")
        .map(|relative| (&web_assets.player, relative))
        .or_else(|| {
            path.strip_prefix("/admin/")
                .map(|relative| (&web_assets.admin, relative))
        })
}

fn sanitize_web_asset_path(path: &str) -> Option<PathBuf> {
    let mut sanitized = PathBuf::new();
    for component in PathBuf::from(path.trim_start_matches('/')).components() {
        match component {
            Component::Normal(segment) => sanitized.push(segment),
            Component::CurDir => {}
            Component::RootDir | Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    Some(sanitized)
}

fn path_has_extension(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    let last = trimmed.rsplit('/').next().unwrap_or_default();
    last.contains('.')
}

fn valid_segment_identity(segment_id: &str) -> bool {
    !segment_id.is_empty()
        && !segment_id.contains('/')
        && !segment_id.contains('\\')
        && !segment_id.contains("..")
}

fn rewrite_hls_variant_manifest(contents: &str, blocking: bool) -> Result<String, String> {
    let mut rewritten = Vec::new();
    for line in contents.lines() {
        if line.starts_with("#EXT-X-MAP:") {
            rewritten.push(rewrite_hls_map_line(line)?);
            continue;
        }
        let segment_id = line.trim();
        if !line.starts_with('#') && !segment_id.is_empty() {
            if !valid_segment_identity(segment_id) {
                return Err(format!(
                    "invalid HLS segment identity in manifest: {segment_id}"
                ));
            }
            rewritten.push(format!("segments/{segment_id}"));
            continue;
        }
        rewritten.push(line.to_string());
        if blocking && line == "#EXT-X-PLAYLIST-TYPE:EVENT" {
            rewritten.push("#EXT-X-SERVER-CONTROL:CAN-BLOCK-RELOAD=YES".to_owned());
        }
    }
    Ok(rewritten.join("\n"))
}

fn rewrite_hls_map_line(line: &str) -> Result<String, String> {
    let Some(uri_start) = line.find("URI=\"") else {
        return Err("HLS map line is missing a URI".to_string());
    };
    let value_start = uri_start + 5;
    let remainder = &line[value_start..];
    let Some(uri_end_offset) = remainder.find('"') else {
        return Err("HLS map line has an unterminated URI".to_string());
    };
    let uri_end = value_start + uri_end_offset;
    let uri = &line[value_start..uri_end];
    if !valid_segment_identity(uri) {
        return Err(format!(
            "invalid HLS init segment identity in manifest: {uri}"
        ));
    }

    let mut rewritten = String::with_capacity(line.len() + "segments/".len());
    rewritten.push_str(&line[..value_start]);
    rewritten.push_str("segments/");
    rewritten.push_str(uri);
    rewritten.push_str(&line[uri_end..]);
    Ok(rewritten)
}

fn map_lease_access_error(error: LeaseAccessError) -> Response {
    match error {
        LeaseAccessError::Unknown | LeaseAccessError::WrongScope => {
            StatusCode::NOT_FOUND.into_response()
        }
        LeaseAccessError::Expired => StatusCode::GONE.into_response(),
        LeaseAccessError::WorkerStarting => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        LeaseAccessError::SessionFailed(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(crate) fn access_token(headers: &HeaderMap) -> Option<String> {
    bearer_token(headers)
        .map(str::to_string)
        .or_else(|| media_browser_token(headers))
        .or_else(|| header_token(headers, "x-emby-token"))
        .or_else(|| header_token(headers, "x-mediabrowser-token"))
}

async fn promote_jellyfin_query_token(mut request: axum::extract::Request, next: Next) -> Response {
    if access_token(request.headers()).is_none()
        && let Some(token) = query_auth_token(request.uri().query())
        && let Ok(header_value) = HeaderValue::from_str(&token)
    {
        request
            .headers_mut()
            .insert(HeaderName::from_static("x-emby-token"), header_value);
    }

    next.run(request).await
}

fn query_auth_token(query: Option<&str>) -> Option<String> {
    let query = query?;
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, value)| {
            (key.eq_ignore_ascii_case("ApiKey") || key.eq_ignore_ascii_case("api_key"))
                && !value.trim().is_empty()
        })
        .map(|(_, value)| value.trim().to_string())
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

fn media_browser_token(headers: &HeaderMap) -> Option<String> {
    let header = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    let params = media_browser_auth_params(header.trim())?;
    auth_param_value(params, "Token")
}

fn header_token(headers: &HeaderMap, name: &'static str) -> Option<String> {
    headers
        .get(name)?
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
}

fn media_browser_auth_params(value: &str) -> Option<&str> {
    const SCHEME: &str = "MediaBrowser";

    (value.len() >= SCHEME.len() && value.get(..SCHEME.len()).is_some_and(|scheme| scheme.eq_ignore_ascii_case(SCHEME)))
        .then(|| value[SCHEME.len()..].trim())
}

fn auth_param_value(params: &str, expected_key: &str) -> Option<String> {
    for segment in auth_param_segments(params) {
        let Some((key, value)) = segment.trim().split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case(expected_key) {
            continue;
        }
        let value = unquote_auth_value(value.trim());
        if !value.trim().is_empty() {
            return Some(value);
        }
    }
    None
}

fn auth_param_segments(value: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0;
    let mut in_quote = false;
    let mut escaped = false;

    for (index, character) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }

        match character {
            '\\' if in_quote => escaped = true,
            '"' => in_quote = !in_quote,
            ',' if !in_quote => {
                segments.push(&value[start..index]);
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }

    segments.push(&value[start..]);
    segments
}

fn unquote_auth_value(value: &str) -> String {
    if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') {
        return value.to_string();
    }

    let mut output = String::new();
    let mut escaped = false;

    for character in value[1..value.len() - 1].chars() {
        if escaped {
            output.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else {
            output.push(character);
        }
    }

    if escaped {
        output.push('\\');
    }

    output
}

fn parse_cookies(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .get(axum::http::header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .map(|header| {
            header
                .split(';')
                .filter_map(|pair| {
                    let (name, value) = pair.trim().split_once('=')?;
                    Some((name.trim().to_string(), value.trim().to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn build_cors_layer(config: &AppConfig) -> CorsLayer {
    let allowed_origins = config
        .web_allowed_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect::<Vec<_>>();

    CorsLayer::new()
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::HEAD,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            AUTHORIZATION,
            CONTENT_TYPE,
            RANGE,
            HeaderName::from_static("x-emby-token"),
            HeaderName::from_static("x-mediabrowser-token"),
            HeaderName::from_static(CLIENT_TOKEN_HEADER_NAME),
            HeaderName::from_static(CLIENT_DEVICE_ID_HEADER_NAME),
        ])
        .expose_headers([ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE])
        .allow_origin(AllowOrigin::list(allowed_origins))
}

fn append_response_cookies(response: &mut Response, cookies: Vec<String>) {
    for cookie in cookies {
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response
                .headers_mut()
                .append(axum::http::header::SET_COOKIE, value);
        }
    }
}

pub(crate) fn is_https_request(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("https"))
        || headers
            .get("origin")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("https://"))
}

pub(crate) fn request_actor(
    app: &Arc<App>,
    headers: &HeaderMap,
    request_is_remote: bool,
) -> std::result::Result<volt_server_core::authz::model::ActorContext, Response> {
    if let Some(token) = presented_client_token(headers)
        && client_is_blocked(app.client_for_token(&token).ok().flatten().as_ref())
    {
        return Err(client_not_authorized_response());
    }
    account_actor(app, headers, request_is_remote)
}

/// The account behind the request's access token, without the denied-client check.
fn account_actor(
    app: &Arc<App>,
    headers: &HeaderMap,
    request_is_remote: bool,
) -> std::result::Result<volt_server_core::authz::model::ActorContext, Response> {
    match access_token(headers) {
        Some(token) => authenticate_http_token(app, &token, request_is_remote),
        None => Ok(app.anonymous_actor(request_is_remote)),
    }
}

/// A device on the home network (private, link-local or unique-local address).
fn is_home_network(peer_addr: SocketAddr) -> bool {
    match peer_addr.ip().to_canonical() {
        std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
        std::net::IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// A client the owner has denied or revoked must not get back in through the
/// compatibility routes, which otherwise only check the account.
pub(crate) fn client_is_blocked(client: Option<&AuthorizedClient>) -> bool {
    client.is_some_and(|client| {
        matches!(
            client.state,
            ClientAuthorizationState::Denied | ClientAuthorizationState::Revoked
        )
    })
}

pub(crate) fn is_remote_request(peer_addr: SocketAddr) -> bool {
    !peer_addr.ip().to_canonical().is_loopback()
}

/// Whether the viewer is outside this server's home network, which is what a user's
/// remote access setting and the internet bitrate cap are about. Rules that need the
/// server computer itself, such as first-run setup, use [`is_remote_request`].
pub(crate) fn is_away_from_home(peer_addr: SocketAddr) -> bool {
    is_remote_request(peer_addr) && !is_home_network(peer_addr)
}

/// The client token a request carries: the `X-Volt-Client` header, else the
/// `volt_client` cookie set for same-origin browser clients.
fn presented_client_token(headers: &HeaderMap) -> Option<String> {
    header_token(headers, CLIENT_TOKEN_HEADER_NAME).or_else(|| {
        parse_cookies(headers)
            .into_iter()
            .find(|(name, value)| name == CLIENT_TOKEN_COOKIE_NAME && !value.is_empty())
            .map(|(_, value)| value)
    })
}

fn approved_client_for_token(app: &App, token: &str) -> Option<AuthorizedClient> {
    app.authorized_client_for_token(token)
        .inspect_err(|error| warn!(%error, "failed to resolve client token"))
        .ok()
        .flatten()
}

fn approved_client_for_headers(app: &App, headers: &HeaderMap) -> Option<AuthorizedClient> {
    presented_client_token(headers).and_then(|token| approved_client_for_token(app, &token))
}

/// A loopback peer that is not relaying for someone else. Requests that arrive
/// through a local reverse proxy carry forwarding headers and are never trusted as
/// local, so proxied internet clients cannot be auto-approved.
fn is_local_request(peer_addr: SocketAddr, headers: &HeaderMap) -> bool {
    peer_addr.ip().is_loopback()
        && ["forwarded", "x-forwarded-for", "x-real-ip"]
            .iter()
            .all(|name| !headers.contains_key(*name))
}

fn resolve_request_client(app: &App, headers: &HeaderMap, peer_addr: SocketAddr) -> RequestClient {
    let presented_token = presented_client_token(headers);
    let client = presented_token
        .as_deref()
        .and_then(|token| approved_client_for_token(app, token));
    RequestClient {
        client,
        presented_token,
        remote_address: Some(peer_addr.ip().to_string()),
        request_is_local: is_local_request(peer_addr, headers),
    }
}

fn request_display(headers: &HeaderMap) -> crate::television::RequestDisplay {
    crate::television::RequestDisplay {
        television: headers
            .get(axum::http::header::USER_AGENT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(crate::television::television_user_agent),
    }
}

/// Top-level fields an operation may select at most once, because each one walks a
/// whole library or hits the database for an unauthenticated caller.
const SINGLE_USE_GRAPHQL_FIELDS: [&str; 9] = [
    "accountLink",
    "acceptInvite",
    "acceptInviteBrowser",
    "resetPasswordWithLink",
    "musicAlbums",
    "books",
    "book",
    "clientAuthorizationStatus",
    "requestClientAuthorization",
];
/// Top-level fields (aliases included) one operation may select.
const MAX_TOP_LEVEL_GRAPHQL_FIELDS: usize = 64;

/// Rejects operations that multiply server work through aliases: too many
/// top-level fields, or an expensive field selected more than once.
fn graphql_request_within_limits(request: &async_graphql::Request) -> bool {
    if !crate::graphql_limits::within_limits(&request.query) {
        return false;
    }
    let Ok(document) = async_graphql::parser::parse_query(&request.query) else {
        // Let the executor report the syntax error.
        return true;
    };
    let mut names = Vec::new();
    for (_, operation) in document.operations.iter() {
        collect_top_level_fields(&document, &operation.node.selection_set.node, &mut names, 0);
    }
    if names.len() > MAX_TOP_LEVEL_GRAPHQL_FIELDS {
        return false;
    }
    SINGLE_USE_GRAPHQL_FIELDS
        .iter()
        .all(|expensive| names.iter().filter(|name| name == expensive).count() <= 1)
}

fn collect_top_level_fields(
    document: &async_graphql::parser::types::ExecutableDocument,
    selection_set: &async_graphql::parser::types::SelectionSet,
    names: &mut Vec<String>,
    depth: usize,
) {
    if depth > 8 || names.len() > MAX_TOP_LEVEL_GRAPHQL_FIELDS {
        return;
    }
    for selection in &selection_set.items {
        match &selection.node {
            Selection::Field(field) => names.push(field.node.name.node.to_string()),
            Selection::InlineFragment(fragment) => collect_top_level_fields(
                document,
                &fragment.node.selection_set.node,
                names,
                depth + 1,
            ),
            Selection::FragmentSpread(spread) => {
                if let Some(fragment) = document.fragments.get(&spread.node.fragment_name.node) {
                    collect_top_level_fields(
                        document,
                        &fragment.node.selection_set.node,
                        names,
                        depth + 1,
                    );
                }
            }
        }
    }
}

/// True when every top-level field of the operation belongs to the public
/// client-authorization surface.
fn graphql_request_is_public(request: &async_graphql::Request) -> bool {
    let Ok(document) = async_graphql::parser::parse_query(&request.query) else {
        return false;
    };
    let operation = match &document.operations {
        DocumentOperations::Single(operation) => operation,
        // Named operations: pick the requested one, or the only one.
        DocumentOperations::Multiple(operations) => {
            let selected = match request.operation_name.as_deref() {
                Some(name) => operations
                    .iter()
                    .find(|(operation_name, _)| operation_name.as_str() == name),
                None if operations.len() == 1 => operations.iter().next(),
                None => None,
            };
            match selected {
                Some((_, operation)) => operation,
                None => return false,
            }
        }
    };
    if operation.node.ty == OperationType::Subscription {
        return false;
    }
    operation
        .node
        .selection_set
        .node
        .items
        .iter()
        .all(|selection| match &selection.node {
            Selection::Field(field) => {
                PUBLIC_GRAPHQL_FIELDS.contains(&field.node.name.node.as_str())
            }
            Selection::FragmentSpread(_) | Selection::InlineFragment(_) => false,
        })
}

async fn require_authorized_client(
    State(state): State<ApiState>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    if approved_client_for_headers(&state.app, request.headers()).is_none() {
        return client_not_authorized_response();
    }
    next.run(request).await
}

fn authorized_socket_client(
    app: &App,
    headers: &HeaderMap,
    payload: &serde_json::Value,
    peer_addr: SocketAddr,
) -> async_graphql::Result<RequestClient> {
    let mut request_client = resolve_request_client(app, headers, peer_addr);
    if request_client.client.is_none() {
        let payload_token =
            serde_json::from_value::<WebsocketConnectionInitPayload>(payload.clone())
                .unwrap_or_default()
                .client_token;
        if let Some(token) = payload_token {
            request_client.client = approved_client_for_token(app, &token);
            request_client.presented_token = Some(token);
        }
    }
    if request_client.client.is_none() {
        return Err(async_graphql::Error::new("client is not authorized")
            .extend_with(|_, extensions| extensions.set("code", CLIENT_NOT_AUTHORIZED_CODE)));
    }
    Ok(request_client)
}

type SocketAuthorization = Option<(
    serde_json::Value,
    volt_server_core::authz::model::ActorContext,
)>;

fn validate_socket_authorization(
    app: &Arc<App>,
    headers: &HeaderMap,
    authorization: &SocketAuthorization,
    peer: SocketAddr,
) -> std::result::Result<(), axum::Error> {
    let Some((payload, original_actor)) = authorization else {
        return Ok(());
    };
    let reject = || {
        axum::Error::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "socket authorization changed; reconnect required",
        ))
    };
    authorized_socket_client(app, headers, payload, peer).map_err(|_| reject())?;
    let mut current =
        authenticated_socket_actor(app, headers, payload.clone(), is_away_from_home(peer))
            .map_err(|_| reject())?;
    // Session activity timestamps and other concurrent sign-ins are not changes
    // to this connection's access. The remaining fields describe its permissions.
    current.session = original_actor.session.clone();
    current.user = original_actor.user.clone();
    current.active_session_count = original_actor.active_session_count;
    if &current != original_actor {
        return Err(reject());
    }
    Ok(())
}

fn client_not_authorized_response() -> Response {
    let mut error = ServerError::new("client is not authorized", None);
    let mut extensions = async_graphql::ErrorExtensionValues::default();
    extensions.set("code", CLIENT_NOT_AUTHORIZED_CODE);
    error.extensions = Some(extensions);
    let response = async_graphql::Response::from_errors(vec![error]);
    (StatusCode::UNAUTHORIZED, GraphQLResponse::from(response)).into_response()
}

fn authenticated_socket_actor(
    app: &Arc<App>,
    headers: &HeaderMap,
    payload: serde_json::Value,
    request_is_remote: bool,
) -> async_graphql::Result<volt_server_core::authz::model::ActorContext> {
    let payload =
        serde_json::from_value::<WebsocketConnectionInitPayload>(payload).unwrap_or_default();
    let token = access_token(headers)
        .or(payload.access_token)
        .ok_or_else(|| {
            auth_graphql_error("authenticated access token required for websocket connections")
        })?;

    match app.authenticate_access_token(&token, request_is_remote) {
        Ok(actor) => Ok(actor),
        Err(access_error) => match app.authenticate_api_key(&token, request_is_remote) {
            Ok(Some(actor)) => Ok(actor),
            Ok(None) => Err(auth_graphql_error(access_error.to_string())),
            Err(error) => Err(auth_graphql_error(error.to_string())),
        },
    }
}

fn authenticate_http_token(
    app: &Arc<App>,
    token: &str,
    request_is_remote: bool,
) -> std::result::Result<volt_server_core::authz::model::ActorContext, Response> {
    match app.authenticate_access_token(token, request_is_remote) {
        Ok(actor) => Ok(actor),
        Err(access_error) => match app.authenticate_api_key(token, request_is_remote) {
            Ok(Some(actor)) => Ok(actor),
            Ok(None) => Err(unauthorized_response(access_error.to_string())),
            Err(error) => Err(unauthorized_response(error.to_string())),
        },
    }
}

fn auth_graphql_error(message: impl Into<String>) -> async_graphql::Error {
    async_graphql::Error::new(message.into())
        .extend_with(|_, extensions| extensions.set("code", "UNAUTHENTICATED"))
}

fn unauthorized_response(message: String) -> Response {
    let mut error = ServerError::new(message, None);
    let mut extensions = async_graphql::ErrorExtensionValues::default();
    extensions.set("code", "UNAUTHENTICATED");
    error.extensions = Some(extensions);
    let response = async_graphql::Response::from_errors(vec![error]);
    (StatusCode::UNAUTHORIZED, GraphQLResponse::from(response)).into_response()
}

fn forbidden_response(message: String) -> Response {
    let mut error = ServerError::new(message, None);
    let mut extensions = async_graphql::ErrorExtensionValues::default();
    extensions.set("code", "FORBIDDEN");
    error.extensions = Some(extensions);
    let response = async_graphql::Response::from_errors(vec![error]);
    (StatusCode::FORBIDDEN, GraphQLResponse::from(response)).into_response()
}

fn finish_tracked_request(
    app: &Arc<App>,
    route: RouteGroup,
    started_at: Instant,
    response: Response,
    execution_error: bool,
) -> Response {
    app.record_http_request(
        route,
        response.status().as_u16(),
        started_at.elapsed(),
        execution_error,
    );
    response
}

#[derive(Debug, Clone, Copy)]
struct ByteRange {
    start: u64,
    end: u64,
}

fn parse_byte_range(header: Option<&HeaderValue>, total_length: u64) -> Option<Option<ByteRange>> {
    let Some(header) = header else {
        return Some(None);
    };
    let header = header.to_str().ok()?;
    let range = header.strip_prefix("bytes=")?;
    if range.contains(',') {
        return None;
    }
    let (start, end) = range.split_once('-')?;
    if start.is_empty() {
        let suffix_length = end.parse::<u64>().ok()?;
        if suffix_length == 0 {
            return None;
        }
        let effective = suffix_length.min(total_length);
        return Some(Some(ByteRange {
            start: total_length.saturating_sub(effective),
            end: total_length.saturating_sub(1),
        }));
    }

    let start = start.parse::<u64>().ok()?;
    let end = if end.is_empty() {
        total_length.saturating_sub(1)
    } else {
        end.parse::<u64>().ok()?
    };
    if start >= total_length || start > end {
        return None;
    }
    Some(Some(ByteRange {
        start,
        end: end.min(total_length.saturating_sub(1)),
    }))
}

fn range_not_satisfiable_response(total_length: u64) -> Response {
    let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    let _ = insert_header(
        response.headers_mut(),
        CONTENT_RANGE,
        &format!("bytes */{total_length}"),
    );
    response
}

fn insert_header(
    headers: &mut HeaderMap,
    name: axum::http::header::HeaderName,
    value: &str,
) -> bool {
    HeaderValue::from_str(value)
        .map(|header| {
            headers.insert(name, header);
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::rewrite_hls_variant_manifest;

    #[test]
    fn a_forwarded_visitor_never_passes_as_the_server_computer() {
        use super::{HeaderMap, forwarded_client_ip};
        assert_eq!(forwarded_client_ip(&HeaderMap::new()), None);
        for (reported, expected) in [
            ("203.0.113.9", "203.0.113.9"),
            ("127.0.0.1, 192.168.1.50", "192.168.1.50"),
            ("127.0.0.1", "0.0.0.0"),
            ("::1", "0.0.0.0"),
            ("::ffff:127.0.0.1", "0.0.0.0"),
            ("nonsense", "0.0.0.0"),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("x-forwarded-for", reported.parse().unwrap());
            assert_eq!(
                forwarded_client_ip(&headers),
                Some(expected.parse().unwrap()),
                "{reported}"
            );
        }
    }

    #[test]
    fn blocking_event_reload_uses_complete_segment_sequence_numbers() {
        use super::{HlsReloadQuery, PlaylistReload, StatusCode, playlist_reload};
        let event = "#EXTM3U\n#EXT-X-PLAYLIST-TYPE:EVENT\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:12\n#EXTINF:2,\nsegment_00012.m4s\n";
        let query = |msn: &str| HlsReloadQuery {
            msn: Some(msn.to_owned()),
            part: None,
        };
        assert!(matches!(
            playlist_reload(event, &query("12")),
            Ok(PlaylistReload::Available)
        ));
        for msn in ["13", "14"] {
            assert!(
                matches!(playlist_reload(event, &query(msn)), Ok(PlaylistReload::Wait(limit)) if limit.as_secs() == 6)
            );
        }
        for msn in ["15", "-1", "", "abc"] {
            assert!(matches!(
                playlist_reload(event, &query(msn)),
                Err(StatusCode::BAD_REQUEST)
            ));
        }
        let invalid_part = HlsReloadQuery {
            msn: None,
            part: Some("0".into()),
        };
        assert!(matches!(
            playlist_reload(event, &invalid_part),
            Err(StatusCode::BAD_REQUEST)
        ));
        let ended = format!("{event}#EXT-X-ENDLIST\n");
        assert!(matches!(
            playlist_reload(&ended, &invalid_part),
            Ok(PlaylistReload::Available)
        ));
        assert!(
            rewrite_hls_variant_manifest(event, true)
                .unwrap()
                .contains("#EXT-X-SERVER-CONTROL:CAN-BLOCK-RELOAD=YES")
        );
    }

    #[test]
    fn socket_authorization_rejects_changed_roles_and_revoked_clients() -> anyhow::Result<()> {
        use super::*;
        use volt_model::identity::access::AssignableRole;
        use volt_server_core::clients::model::{ClientAuthorizationRequestCommand, ClientSelector};
        use volt_server_core::identity::model::{
            CreateUserCommand, DeviceRegistration, SignInCommand,
        };
        let root = tempfile::tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = root.path().join("volt.sqlite3");
        config.search_data_dir = root.path().join("search");
        config.smg_base_url = None;
        let app = Arc::new(App::new(config)?);
        app.bootstrap_owner("owner", "Owner", "test-password")?;
        let user = app.create_user_as_with_action(
            &app.system_action_context(),
            &app.system_actor(),
            CreateUserCommand {
                username: "socket-test".into(),
                display_name: "Socket".into(),
                password: "test-password".into(),
                role: AssignableRole::Admin,
            },
        )?;
        let outcome = app.request_client_authorization_with_action(
            &app.system_action_context(),
            ClientAuthorizationRequestCommand {
                client_device_id: "socket-test".into(),
                name: "Socket".into(),
                platform: "test".into(),
                request_is_local: true,
                request_is_remote: false,
                remote_address: Some("127.0.0.1".into()),
                presented_token: None,
            },
        )?;
        let token = outcome.client_token.unwrap();
        let session = app.sign_in(SignInCommand {
            username: "socket-test".into(),
            password: "test-password".into(),
            request_is_remote: false,
            device: DeviceRegistration {
                client_device_id: "socket-test".into(),
                name: "Socket".into(),
                platform: "test".into(),
            },
        })?;
        let peer = "127.0.0.1:1234".parse()?;
        let headers = HeaderMap::new();
        let payload = serde_json::json!({"accessToken":session.access_token, "clientToken": token});
        let actor = authenticated_socket_actor(&app, &headers, payload.clone(), false)
            .map_err(|e| anyhow::anyhow!(e.message))?;
        let snapshot = Some((payload, actor));
        assert!(validate_socket_authorization(&app, &headers, &snapshot, peer).is_ok());
        app.set_user_role(&app.system_actor(), user.profile.id, AssignableRole::User)?;
        assert!(
            validate_socket_authorization(&app, &headers, &snapshot, peer).is_err(),
            "an old admin socket must not retain admin permissions"
        );
        let (payload, _) = snapshot.unwrap();
        let actor = authenticated_socket_actor(&app, &headers, payload.clone(), false)
            .map_err(|e| anyhow::anyhow!(e.message))?;
        let snapshot = Some((payload, actor));
        assert!(validate_socket_authorization(&app, &headers, &snapshot, peer).is_ok());
        let client = app.client_for_device_id("socket-test")?.unwrap();
        app.revoke_client_with_action(
            &app.system_action_context(),
            &app.system_actor(),
            ClientSelector::Id(client.id),
        )?;
        assert!(validate_socket_authorization(&app, &headers, &snapshot, peer).is_err());
        Ok(())
    }

    #[test]
    fn variant_manifest_rewrite_should_scope_segments_under_the_lease_route() {
        let manifest = concat!(
            "#EXTM3U\n",
            "#EXT-X-VERSION:7\n",
            "#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"\n",
            "#EXTINF:4.0,\n",
            "segment_00000.m4s\n",
        );

        let rewritten =
            rewrite_hls_variant_manifest(manifest, false).expect("manifest should rewrite");

        assert!(rewritten.contains("URI=\"segments/init.mp4\",BYTERANGE=\"720@0\""));
        assert!(rewritten.contains("segments/segment_00000.m4s"));
    }

    #[test]
    fn variant_manifest_rewrite_should_reject_invalid_segment_identity() {
        let manifest = "#EXTM3U\n#EXTINF:4.0,\n../segment_00000.m4s\n";

        let error =
            rewrite_hls_variant_manifest(manifest, false).expect_err("manifest should fail");

        assert!(error.contains("invalid HLS segment identity"));
    }

    #[test]
    fn variant_manifest_rewrite_should_reject_invalid_init_identity() {
        let manifest = "#EXTM3U\n#EXT-X-MAP:URI=\"../init.mp4\"\n";

        let error =
            rewrite_hls_variant_manifest(manifest, false).expect_err("manifest should fail");

        assert!(error.contains("invalid HLS init segment identity"));
    }
}

async fn local_video_artwork_handler(
    State(state): State<ApiState>,
    AxumPath((kind, id)): AxumPath<(String, String)>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match request_actor(&state.app, &headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    local_video_artwork_response(&state, &actor, &kind, &id).await
}

pub(crate) async fn local_video_artwork_response(
    state: &ApiState,
    actor: &volt_server_core::authz::model::ActorContext,
    kind: &str,
    id: &str,
) -> Response {
    let source = match kind {
        "source" => match id.parse::<MediaSourceId>() {
            Ok(id) => state.app.playback_media_source(actor, id),
            Err(_) => return StatusCode::NOT_FOUND.into_response(),
        },
        "episode" => state.app.file_media_source(actor, id),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let source = match source {
        Ok(Some(source)) => source,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return bad_request_or_forbidden_response(error.to_string()),
    };
    let path = volt_server_core::metadata::local_video::thumbnail_path(
        state.app.config(),
        source.id,
        &source.source_signature_value,
    );
    if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
        // Two encoder lanes bound CPU use and serialize requests for the same source.
        static LANES: [tokio::sync::Mutex<()>; 2] =
            [const { tokio::sync::Mutex::const_new(()) }; 2];
        let lane = usize::from(source.id.0.as_bytes()[15]) % LANES.len();
        let guard = LANES[lane].lock().await;
        let app = state.app.clone();
        let result = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            volt_server_core::metadata::local_video::LocalVideoMetadata::new(app.config())
                .thumbnail(&source)
        })
        .await;
        if !matches!(result, Ok(Ok(_))) {
            return StatusCode::NOT_FOUND.into_response();
        }
    }
    match tokio::fs::read(path).await {
        Ok(bytes) => (
            [
                (CONTENT_TYPE, "image/webp"),
                (CACHE_CONTROL, "private, no-cache"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The channel picture for a downloaded video, looked up on YouTube once and cached.
async fn channel_avatar_handler(
    State(state): State<ApiState>,
    AxumPath(source_id): AxumPath<String>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match request_actor(&state.app, &headers, is_away_from_home(peer_addr)) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Ok(source_id) = source_id.parse::<MediaSourceId>() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let source = match state.app.playback_media_source(&actor, source_id) {
        Ok(Some(source)) => source,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return bad_request_or_forbidden_response(error.to_string()),
    };
    // One lookup at a time keeps a full Subscriptions row from bursting requests at YouTube.
    static LOOKUP: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let guard = LOOKUP.lock().await;
    let app = state.app.clone();
    let avatar = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        use volt_server_core::metadata::channel_avatar;
        let lookup = channel_avatar::lookup_for_source(app.config(), &source)?;
        channel_avatar::channel_avatar(app.config(), &lookup).ok().flatten()
    })
    .await;
    match avatar {
        Ok(Some(avatar)) => (
            [
                (CONTENT_TYPE, avatar.content_type),
                (CACHE_CONTROL, "private, max-age=86400"),
            ],
            avatar.bytes,
        )
            .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn cached_artwork_handler(
    State(state): State<ApiState>,
    AxumPath((key, variant)): AxumPath<(String, String)>,
) -> Response {
    cached_artwork_response(&state, &key, &variant).await
}

pub(crate) async fn cached_artwork_response(state: &ApiState, key: &str, variant: &str) -> Response {
    let Some(path) = volt_server_core::metadata::artwork_cache::ArtworkCache::asset_path(
        state.app.config(),
        key,
        variant,
    ) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let bytes = match tokio::fs::read(&path).await {
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound && variant == "background.webp" =>
        {
            // Some provider releases supply only a poster. Landscape browse tiles still need an image.
            tokio::fs::read(path.with_file_name("poster.webp")).await
        }
        result => result,
    };
    match bytes {
        Ok(bytes) => (
            [
                (CONTENT_TYPE, "image/webp"),
                (CACHE_CONTROL, "public, max-age=31536000, immutable"),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn measure_upload(
    State(state): State<ApiState>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    use tokio_stream::StreamExt;
    let remote = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|peer| upload_is_remote(peer.0.ip()));
    let response = next.run(request).await;
    let Some(remote) = remote else {
        return response;
    };
    let (parts, body) = response.into_parts();
    let counted = body.into_data_stream().map(move |result| {
        if let Ok(bytes) = &result {
            state.app.record_upload(remote, bytes.len() as u64);
        }
        result
    });
    Response::from_parts(parts, Body::from_stream(counted))
}

fn upload_is_remote(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => !(ip.is_loopback() || ip.is_private() || ip.is_link_local()),
        std::net::IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(|ip| upload_is_remote(ip.into()))
            .unwrap_or(!(ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local())),
    }
}

#[cfg(test)]
mod upload_network_tests {
    #[test]
    fn classifies_socket_peer_without_trusting_forwarded_headers() {
        for ip in [
            "127.0.0.1",
            "192.168.1.5",
            "10.2.3.4",
            "172.16.1.1",
            "::1",
            "::ffff:192.168.1.2",
            "fd00::1",
        ] {
            assert!(!super::upload_is_remote(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.1.1", "2606:4700::1111"] {
            assert!(super::upload_is_remote(ip.parse().unwrap()), "{ip}");
        }
    }
}
