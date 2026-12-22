use std::ffi::{CStr, CString, c_char};
use std::fmt;
use std::ptr;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use volt_client_core::artifacts::graphql::{
    ARTIFACT_EVENT_HISTORY_QUERY, DELETE_SUBTITLE_ARTIFACT_MUTATION,
    DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION, DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION,
    DERIVE_PENDING_TRICKPLAY_ARTIFACTS_MUTATION, LOAD_SEEK_ARTIFACT_COUNTS_QUERY,
    LOAD_SEEK_ARTIFACT_QUERY, LOAD_SUBTITLES_QUERY, LOAD_TRICKPLAY_TILES_QUERY,
};
use volt_client_core::artifacts::projection::ArtifactEventHistoryBatch;
use volt_client_core::artwork::graphql::{
    CLEAR_PRIMARY_ARTWORK_MUTATION, LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY,
    LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY, LOAD_PRIMARY_ARTWORK_QUERY,
    PRIMARY_ARTWORK_EVENT_HISTORY_QUERY,
};
use volt_client_core::artwork::projection::PrimaryArtworkEventHistoryBatch;
use volt_client_core::auth::native::{native_session_snapshot, signed_out_auth_snapshot};
use volt_client_core::accounts::store::{AccountKey, AccountRoster, SavedAccount, SavedServer};
use volt_client_core::admin::graphql::{
    APPROVE_CLIENT_MUTATION, CREATE_USER_MUTATION, DENY_CLIENT_MUTATION,
    LOAD_ADMIN_LIBRARIES_QUERY, LOAD_ADMIN_USERS_QUERY, LOAD_CLIENTS_QUERY,
    LOAD_METADATA_PROVIDER_STATUS_QUERY, LOAD_SERVER_ACCESS_POLICY_QUERY, REVOKE_CLIENT_MUTATION,
    SET_SERVER_ACCESS_POLICY_MUTATION, SET_USER_DISABLED_MUTATION, SET_USER_PASSWORD_MUTATION,
    SET_USER_ROLE_MUTATION,
};
use volt_client_core::collections::graphql::{
    ADD_COLLECTION_ITEMS_MUTATION, COLLECTION_EVENT_HISTORY_QUERY, COLLECTION_QUERY,
    COLLECTIONS_CONTAINING_ITEM_QUERY, COLLECTIONS_QUERY, CREATE_COLLECTION_MUTATION,
    REMOVE_COLLECTION_ITEMS_MUTATION,
};
use volt_client_core::collections::projection::{
    AddCollectionItemsSnapshot, CollectionEventHistoryBatch, CollectionQuerySnapshot,
    CollectionsContainingItemQuerySnapshot, CollectionsQuerySnapshot, CreateCollectionSnapshot,
    RemoveCollectionItemsSnapshot,
};
use volt_client_core::connect::authorization::{
    CLIENT_AUTHORIZATION_STATUS_QUERY, CLIENT_NOT_AUTHORIZED_CODE, CLIENT_TOKEN_HEADER,
    CREATE_ACCOUNT_MUTATION, ClientAuthorizationInput, ClientAuthorizationRequest, PollBackoff,
    REQUEST_CLIENT_AUTHORIZATION_MUTATION, SERVER_IDENTITY_QUERY,
};
use volt_client_core::connect::handshake::{handshake_url, parse_handshake};
use volt_client_core::connect::host::normalize_host_input;
use volt_client_core::devices::graphql::{
    DEVICE_EVENT_HISTORY_QUERY, LOAD_CURRENT_DEVICE_QUERY, LOAD_DEVICES_QUERY,
    RENAME_CURRENT_DEVICE_MUTATION, SET_DEVICE_CUSTOM_NAME_MUTATION,
    UPDATE_DEVICE_CAPABILITIES_MUTATION,
};
use volt_client_core::devices::projection::{
    CurrentDeviceSnapshot, DeviceEventHistoryBatch, DeviceListSnapshot, DeviceSnapshot,
};
use volt_client_core::identity::graphql::{
    CHANGE_MY_PASSWORD_MUTATION, LOAD_CURRENT_SESSION_QUERY, LOAD_SESSIONS_QUERY,
    LOAD_VIEWER_QUERY, REFRESH_SESSION_MUTATION, SESSION_EVENT_HISTORY_QUERY, SIGN_OUT_MUTATION,
};
use volt_client_core::identity::projection::{
    CurrentSessionSnapshot, SessionEventHistoryBatch, SessionListSnapshot, ViewerQuerySnapshot,
};
use volt_client_core::jobs::graphql::{
    JOB_EVENT_HISTORY_QUERY, LOAD_JOB_RUN_QUERY, LOAD_JOB_RUNS_QUERY, LOAD_JOBS_QUERY,
    RUN_JOB_NOW_MUTATION,
};
use volt_client_core::jobs::projection::{
    JobEventHistoryBatch, JobRunQuerySnapshot, JobRunsSnapshot, JobsSnapshot, RunJobNowSnapshot,
};
use volt_client_core::library::graphql::{
    ADD_LIBRARY_ROOT_MUTATION, LIBRARY_EVENT_HISTORY_QUERY, LOAD_LIBRARY_INGEST_CANDIDATES_QUERY,
    LOAD_LIBRARY_ROOTS_QUERY, LOAD_PLAYER_HOME_QUERY, LOAD_PLAYER_LIBRARIES_QUERY,
    LOAD_PLAYER_LIBRARY_QUERY, LOAD_PLAYER_SEARCH_QUERY, LOAD_PLAYER_SEASON_QUERY,
    LOAD_PLAYER_TITLE_QUERY, SCAN_LIBRARY_ROOT_MUTATION, UPDATE_EPISODE_METADATA_MUTATION,
    UPDATE_MOVIE_METADATA_MUTATION, UPDATE_SEASON_METADATA_MUTATION,
    UPDATE_SERIES_METADATA_MUTATION,
};
use volt_client_core::library::projection::LibraryEventHistoryBatch;
use volt_client_core::operations::graphql::{
    LOAD_EVENT_LOG_STATS_QUERY, LOAD_HARDWARE_ACCELERATION_STATUS_QUERY,
    LOAD_MEDIA_RUNTIME_STATUS_QUERY, LOAD_OPERATIONS_DASHBOARD_QUERY, LOAD_REQUEST_HISTORY_QUERY,
    LOAD_RESOURCE_HISTORY_QUERY, OPERATIONS_EVENT_HISTORY_QUERY,
    REVALIDATE_HARDWARE_ACCELERATION_MUTATION, SET_HARDWARE_ACCELERATION_POLICY_MUTATION,
};
use volt_client_core::operations::projection::{
    EventLogStatsQuerySnapshot, HardwareAccelerationStatusQuerySnapshot,
    MediaRuntimeStatusQuerySnapshot, OperationsDashboardQuerySnapshot, OperationsEventHistoryBatch,
    RequestHistoryQuerySnapshot, ResourceHistoryQuerySnapshot,
    RevalidateHardwareAccelerationSnapshot, SetHardwareAccelerationPolicySnapshot,
};
use volt_client_core::personalization::graphql::{
    DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY, LOAD_DISPLAY_PREFERENCES_QUERY,
    LOAD_USER_ITEM_DATA_FOR_PLAYABLE_QUERY, LOAD_USER_ITEM_DATA_QUERY,
    SAVE_DISPLAY_PREFERENCES_MUTATION, SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION,
    SET_USER_ITEM_FAVORITE_MUTATION, SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION,
    SET_USER_ITEM_PLAYED_MUTATION, SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION,
    SET_USER_ITEM_RATING_MUTATION, USER_ITEM_DATA_EVENT_HISTORY_QUERY,
};
use volt_client_core::personalization::projection::{
    DisplayPreferencesEventHistoryBatch, DisplayPreferencesSnapshot, UserItemDataEventHistoryBatch,
    UserItemDataSnapshot,
};
use volt_client_core::playback::control_projection::{
    ActivePlaybackSessionSnapshot, PlaybackControlPayloadSnapshot, PlaybackDecisionSnapshot,
};
use volt_client_core::playback::graphql::{
    ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY, ACTIVE_PLAYBACK_SESSIONS_QUERY,
    END_PLAYBACK_SESSION_MUTATION, LOAD_PLAYABLE_FOR_WATCH_QUERY,
    LOAD_PLAYBACK_BOOKMARK_FOR_PLAYABLE_QUERY, LOAD_PLAYBACK_BOOKMARK_QUERY,
    PING_PLAYBACK_SESSION_MUTATION, PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY, PLAYBACK_DECISION_QUERY,
    PLAYBACK_EVENT_HISTORY_QUERY, PLAYBACK_SESSION_QUERY, REPORT_PLAYBACK_PROGRESS_MUTATION,
    SEEK_PLAYBACK_MUTATION, SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION,
    START_PLAYBACK_MUTATION,
};
use volt_client_core::playback::native::{
    absolutize_playback_payload, flutter_native_playback_profile_input as native_playback_profile,
    playback_stream_value as playback_stream, resolve_watch_start_position_ms,
};
use volt_client_core::playback::projection::{
    PlaybackBookmarkEventHistoryBatch, PlaybackBookmarkSnapshot, PlaybackEventHistoryBatch,
    PlaybackSessionSnapshot,
};
use volt_client_core::playback::watch_projection::PlayableForWatchSnapshot;
use volt_client_core::playlists::graphql::{
    ADD_PLAYLIST_ITEMS_MUTATION, CREATE_PLAYLIST_MUTATION, MOVE_PLAYLIST_ITEM_MUTATION,
    PLAYLIST_EVENT_HISTORY_QUERY, PLAYLIST_QUERY, PLAYLISTS_QUERY, REMOVE_PLAYLIST_ITEMS_MUTATION,
    REMOVE_PLAYLIST_SHARE_MUTATION, UPDATE_PLAYLIST_MUTATION, UPDATE_PLAYLIST_SHARE_MUTATION,
};
use volt_client_core::playlists::projection::{
    AddPlaylistItemsSnapshot, CreatePlaylistSnapshot, MovePlaylistItemSnapshot,
    PlaylistEventHistoryBatch, PlaylistQuerySnapshot, PlaylistsQuerySnapshot,
    RemovePlaylistItemsSnapshot, RemovePlaylistShareSnapshot, UpdatePlaylistShareSnapshot,
    UpdatePlaylistSnapshot,
};
use volt_client_core::projection::event::{
    CLIENT_INVALIDATION_HISTORY_QUERY, ClientInvalidationHistoryBatch, EVENT_HISTORY_QUERY,
    EventEnvelopeSnapshot, EventEnvelopeSnapshotError, EventHistoryBatch, event_history_variables,
};
use volt_client_core::projection::state::ProjectionState;
use volt_client_core::runtime::RuntimeCore;
use volt_client_core::search::graphql::{LOAD_SEARCH_STATUS_QUERY, SEARCH_QUERY};
use volt_client_core::search::projection::{SearchQuerySnapshot, SearchStatusQuerySnapshot};
use volt_client_core::{ClientConfig, ClientCore};

pub const VOLT_NATIVE_ABI_VERSION: u32 = 1;
const NATIVE_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const NATIVE_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Per-candidate budget when resolving typed server input. A TLS attempt against a
/// plain-HTTP port can otherwise stall for the whole request timeout.
const SERVER_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a successful fallback candidate waits for a preferred one (https) still
/// in flight before it is used.
const SERVER_PROBE_PREFERENCE_GRACE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativeErrorKind {
    Auth,
    Decode,
    Graphql,
    Http,
    InvalidInput,
    Network,
    Timeout,
    Unknown,
}

impl NativeErrorKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::Decode => "decode",
            Self::Graphql => "graphql",
            Self::Http => "http",
            Self::InvalidInput => "invalid_input",
            Self::Network => "network",
            Self::Timeout => "timeout",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug)]
struct NativeCallError {
    kind: NativeErrorKind,
    message: String,
    code: Option<String>,
    status_code: Option<u16>,
}

impl NativeCallError {
    fn new(kind: NativeErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            code: None,
            status_code: None,
        }
    }

    fn with_code(mut self, code: Option<String>) -> Self {
        self.code = code;
        self
    }

    fn with_status_code(mut self, status_code: u16) -> Self {
        self.status_code = Some(status_code);
        self
    }

    fn retryable(&self) -> bool {
        match self.kind {
            NativeErrorKind::Network | NativeErrorKind::Timeout => true,
            NativeErrorKind::Http => self
                .status_code
                .is_some_and(|status| status == 408 || status == 429 || status >= 500),
            _ => false,
        }
    }

    fn into_anyhow(self) -> anyhow::Error {
        anyhow::Error::new(self)
    }
}

impl fmt::Display for NativeCallError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for NativeCallError {}

const OWNER_BOOTSTRAP_STATUS_QUERY: &str = r#"
query LoadOwnerBootstrapStatus {
  ownerBootstrapStatus {
    allowed
  }
}
"#;

const SIGN_IN_MUTATION: &str = r#"
mutation SignIn($input: SignInInput!) {
  signIn(input: $input) {
    viewer {
      id
      username
      displayName
      disabled
      role
      policy {
        remoteAccessAllowed
        playbackAllowed
        downloadAllowed
        transcodingAllowed
        maxActiveSessions
      }
      access {
        global
        libraries {
          libraryId
          actions
        }
        devices {
          deviceId
          actions
        }
        sessions {
          sessionId
          actions
        }
      }
    }
    session {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
    }
    accessToken
    refreshToken
    accessTokenExpiresAtMs
  }
}
"#;

const BOOTSTRAP_OWNER_MUTATION: &str = r#"
mutation BootstrapOwner($input: BootstrapOwnerInput!) {
  bootstrapOwner(input: $input) {
    viewer {
      id
      username
      displayName
      disabled
      role
      policy {
        remoteAccessAllowed
        playbackAllowed
        downloadAllowed
        transcodingAllowed
        maxActiveSessions
      }
      access {
        global
        libraries {
          libraryId
          actions
        }
        devices {
          deviceId
          actions
        }
        sessions {
          sessionId
          actions
        }
      }
    }
    session {
      id
      userId
      deviceId
      authentication
      lastSeenAtMs
      revoked
    }
    accessToken
    refreshToken
    accessTokenExpiresAtMs
  }
}
"#;

#[derive(Debug)]
pub struct VoltNativeRuntime {
    core: ClientCore,
    runtime: Mutex<RuntimeCore>,
    projection: Mutex<ProjectionState>,
    http: Client,
    state: Mutex<NativeState>,
}

#[derive(Debug, Clone)]
struct NativeState {
    access_token: Option<String>,
    refresh_token: Option<String>,
    auth_snapshot: Value,
    /// Server-issued client token, sent as `X-Volt-Client` on every request.
    /// Survives sign-out: it authorises the install, not the user.
    client_token: Option<String>,
    authorization_poll: PollBackoff,
}

impl Default for NativeState {
    fn default() -> Self {
        Self {
            access_token: None,
            refresh_token: None,
            auth_snapshot: signed_out_auth_snapshot(),
            client_token: None,
            authorization_poll: PollBackoff::new(),
        }
    }
}

impl VoltNativeRuntime {
    fn new(endpoint: String) -> Result<Self> {
        let endpoint = normalize_endpoint(&endpoint)?;
        let config = ClientConfig { endpoint };
        let http = Client::builder()
            .user_agent("Volt Flutter Native")
            .connect_timeout(NATIVE_CONNECT_TIMEOUT)
            .timeout(NATIVE_REQUEST_TIMEOUT)
            .build()
            .context("failed to build HTTP client")?;

        Ok(Self {
            core: ClientCore::new(config.clone()),
            runtime: Mutex::new(RuntimeCore::new(config)),
            projection: Mutex::new(ProjectionState::new()),
            http,
            state: Mutex::new(NativeState::default()),
        })
    }

    fn call(&self, method: &str, payload: Value) -> Result<Value> {
        match method {
            "authSnapshot" => Ok(self.state()?.auth_snapshot.clone()),
            "normalizeHostInput" => normalize_host_input_value(&payload),
            "resolveServer" => self.resolve_server(payload),
            "handshake" => self.handshake(payload),
            "setClientToken" => self.set_client_token(payload),
            "musicAlbums" => self.graphql_authenticated("query MusicAlbums { musicAlbums { id title artist artworkUrl tracks { id title artist durationMs streamUrl format bitrateKbps lyrics } } }", json!({})),
            "liveTv" => self.graphql_authenticated("query($guide:Boolean!,$refresh:Boolean!){liveTv(guide:$guide,refresh:$refresh)}",json!({"guide":payload.get("guide").and_then(Value::as_bool).unwrap_or(false),"refresh":payload.get("refresh").and_then(Value::as_bool).unwrap_or(false)})),
            "liveTvSettings" => self.graphql_authenticated("query{liveTvSettings}",json!({})),
            "configureLiveTv" => self.graphql_authenticated("mutation($enabled:Boolean!,$freeProvider:String!){configureLiveTv(enabled:$enabled,freeProvider:$freeProvider)}",payload),
            "addLiveTvSource" => self.graphql_authenticated("mutation($name:String!,$kind:String!,$url:String!,$guideUrl:String,$deviceGuide:Boolean!){addLiveTvSource(name:$name,kind:$kind,url:$url,guideUrl:$guideUrl,deviceGuide:$deviceGuide)}",payload),
            "removeLiveTvSource" => self.graphql_authenticated("mutation($sourceId:String!){removeLiveTvSource(sourceId:$sourceId)}",payload),
            "refreshLiveTv" => self.graphql_authenticated("mutation{refreshLiveTv}",json!({})),
            "kodiMenu" => self.graphql_authenticated("query($sourceId:String!,$folder:String!){kodiMenu(sourceId:$sourceId,folder:$folder)}",payload),
            "startLiveTv" => self.graphql_authenticated("mutation($channelId:String!){startLiveTv(channelId:$channelId)}",payload),
            "liveTvRecordings" => self.graphql_authenticated("query { liveTvRecordings }", json!({})),
            "scheduleLiveTvRecording" => self.graphql_authenticated("mutation($channelId:String!,$startsAt:String!){scheduleLiveTvRecording(channelId:$channelId,startsAt:$startsAt)}",payload),
            "cancelLiveTvRecording" => self.graphql_authenticated("mutation($id:String!){cancelLiveTvRecording(id:$id)}", payload),
            "stopLiveTv" => self.graphql_authenticated("mutation($sessionId:String!){stopLiveTv(sessionId:$sessionId)}",payload),
            "prepareTrailer" => self.graphql_authenticated("mutation PrepareTrailer($itemRef: String!) { prepareTrailer(itemRef:$itemRef) { state message streamUrl provider } }", json!({"itemRef":required_string(&payload,"itemRef")?})),
            "lockProfile" => {
                self.graphql_authenticated("mutation { lockProfile }", json!({}))?;
                self.clear_session()?;
                Ok(self.state()?.auth_snapshot.clone())
            }
            "clearSession" => {
                self.clear_session()?;
                Ok(self.state()?.auth_snapshot.clone())
            }
            "requestClientAuthorization" => self.request_client_authorization(payload),
            "clientAuthorizationStatus" => self.client_authorization_status(payload),
            "loadServerIdentity" => self.graphql_public(SERVER_IDENTITY_QUERY, json!({})),
            "createAccount" => self.create_account(payload),
            // Server settings (admin accounts only; the server enforces it).
            "loadAdminUsers" => self.graphql_authenticated(LOAD_ADMIN_USERS_QUERY, json!({})),
            "createUser" => self.admin_create_user(payload),
            "setAccountProfile" => self.graphql_authenticated(
                "mutation SetAccountProfile($input: SetAccountProfileInput!) { setAccountProfile(input:$input) { ageGroup pinEnabled } }",
                json!({"input":payload}),
            ),
            "setUserRole" => self.graphql_authenticated(
                SET_USER_ROLE_MUTATION,
                json!({
                    "userId": required_string(&payload, "userId")?,
                    "role": required_string(&payload, "role")?,
                }),
            ),
            "setUserDisabled" => self.graphql_authenticated(
                SET_USER_DISABLED_MUTATION,
                json!({
                    "userId": required_string(&payload, "userId")?,
                    "disabled": payload["disabled"].as_bool().unwrap_or(false),
                }),
            ),
            "setUserPassword" => self.graphql_authenticated(
                SET_USER_PASSWORD_MUTATION,
                json!({ "input": {
                    "userId": required_string(&payload, "userId")?,
                    "newPassword": required_string(&payload, "newPassword")?,
                }}),
            ),
            "loadClients" => self.graphql_authenticated(LOAD_CLIENTS_QUERY, json!({})),
            "approveClient" => self.graphql_authenticated(
                APPROVE_CLIENT_MUTATION,
                json!({
                    "id": optional_str(&payload, "id"),
                    "pairingCode": optional_str(&payload, "pairingCode"),
                }),
            ),
            "denyClient" => self.graphql_authenticated(
                DENY_CLIENT_MUTATION,
                json!({ "id": required_string(&payload, "id")? }),
            ),
            "revokeClient" => self.graphql_authenticated(
                REVOKE_CLIENT_MUTATION,
                json!({ "id": required_string(&payload, "id")? }),
            ),
            "loadServerAccessPolicy" => {
                self.graphql_authenticated(LOAD_SERVER_ACCESS_POLICY_QUERY, json!({}))
            }
            "setServerAccessPolicy" => self.graphql_authenticated(
                SET_SERVER_ACCESS_POLICY_MUTATION,
                json!({ "input": {
                    "accountCreationAllowed": payload.get("accountCreationAllowed").cloned().unwrap_or(Value::Null),
                    "trustLoopbackClients": payload.get("trustLoopbackClients").cloned().unwrap_or(Value::Null),
                }}),
            ),
            "loadServerStatus" => self.load_server_status(),
            "loadAdminLibraries" => self.graphql_authenticated(LOAD_ADMIN_LIBRARIES_QUERY, json!({})),
            "rosterUpsertServer" => roster_call(&payload, |roster, payload| {
                let server: SavedServer = serde_json::from_value(payload["server"].clone())?;
                roster.upsert_server(server);
                Ok(())
            }),
            "rosterRenameServer" => roster_call(&payload, |roster, payload| {
                roster.rename_server(
                    &required_string(payload, "serverId")?,
                    payload["label"].as_str().map(ToString::to_string),
                );
                Ok(())
            }),
            "rosterForgetServer" => roster_call(&payload, |roster, payload| {
                roster.forget_server(&required_string(payload, "serverId")?);
                Ok(())
            }),
            "rosterRememberAccount" => roster_call(&payload, |roster, payload| {
                let account: SavedAccount = serde_json::from_value(payload["account"].clone())?;
                roster.remember_account(account, payload["nowMs"].as_u64().unwrap_or(0));
                Ok(())
            }),
            "rosterSignOutAccount" => roster_call(&payload, |roster, payload| {
                roster.sign_out(&roster_key(payload)?);
                Ok(())
            }),
            "rosterRemoveAccount" => roster_call(&payload, |roster, payload| {
                roster.remove_account(&roster_key(payload)?);
                Ok(())
            }),
            "nativePlaybackProfile" => Ok(native_playback_profile()),
            "loadOwnerBootstrapStatus" => {
                self.graphql_public(OWNER_BOOTSTRAP_STATUS_QUERY, json!({}))
            }
            "signIn" => self.sign_in(payload),
            "completeRequiredPasswordChange" => self.graphql_public(
                "mutation ChangeRequiredPassword($username:String!,$currentPassword:String!,$newPassword:String!,$authenticatorCode:String){completeRequiredPasswordChange(username:$username,currentPassword:$currentPassword,newPassword:$newPassword,authenticatorCode:$authenticatorCode)}",
                payload,
            ),
            "bootstrapOwner" => self.bootstrap_owner(payload),
            "restoreSession" | "refreshSession" => self.refresh_session(payload),
            "signOut" => self.sign_out(payload),
            "changeMyPassword" => self.change_my_password(payload),
            "loadViewer" => self.load_viewer(),
            "loadCurrentSession" => self.load_current_session(),
            "loadSessions" => self.load_sessions(),
            "loadSessionEventHistory" => self.load_session_event_history(payload),
            "loadJobs" => self.load_jobs(payload),
            "loadJobRuns" => self.load_job_runs(payload),
            "loadJobRun" => self.load_job_run(payload),
            "loadJobEventHistory" => self.load_job_event_history(payload),
            "runJobNow" => self.run_job_now(payload),
            "loadCollection" => self.load_collection(payload),
            "loadCollections" => self.load_collections(payload),
            "loadCollectionsContainingItem" => self.load_collections_containing_item(payload),
            "loadCollectionEventHistory" => self.load_collection_event_history(payload),
            "createCollection" => self.create_collection(payload),
            "addCollectionItems" => self.add_collection_items(payload),
            "removeCollectionItems" => self.remove_collection_items(payload),
            "loadPlaylist" => self.load_playlist(payload),
            "loadPlaylists" => self.load_playlists(payload),
            "loadPlaylistEventHistory" => self.load_playlist_event_history(payload),
            "createPlaylist" => self.create_playlist(payload),
            "updatePlaylist" => self.update_playlist(payload),
            "addPlaylistItems" => self.add_playlist_items(payload),
            "movePlaylistItem" => self.move_playlist_item(payload),
            "removePlaylistItems" => self.remove_playlist_items(payload),
            "updatePlaylistShare" => self.update_playlist_share(payload),
            "removePlaylistShare" => self.remove_playlist_share(payload),
            "loadOperationsDashboard" => self.load_operations_dashboard(),
            "loadEventLogStats" => self.load_event_log_stats(),
            "loadMediaRuntimeStatus" => self.load_media_runtime_status(),
            "loadHardwareAccelerationStatus" => self.load_hardware_acceleration_status(),
            "revalidateHardwareAcceleration" => self.revalidate_hardware_acceleration(),
            "setHardwareAccelerationPolicy" => self.set_hardware_acceleration_policy(payload),
            "loadResourceHistory" => self.load_resource_history(payload),
            "loadRequestHistory" => self.load_request_history(payload),
            "loadOperationsEventHistory" => self.load_operations_event_history(payload),
            "loadSearch" => self.load_search(payload),
            "loadSearchStatus" => self.load_search_status(),
            "loadCurrentDevice" => self.load_current_device(),
            "loadDevices" => self.load_devices(),
            "loadDeviceEventHistory" => self.load_device_event_history(payload),
            "renameCurrentDevice" => self.rename_current_device(payload),
            "setDeviceCustomName" => self.set_device_custom_name(payload),
            "updateDeviceCapabilities" => self.update_device_capabilities(payload),
            "loadLibraryRoots" => self.graphql_authenticated(LOAD_LIBRARY_ROOTS_QUERY, json!({})),
            "loadLibraryIngestCandidates" => self.load_library_ingest_candidates(payload),
            "loadLibraryEventHistory" => self.load_library_event_history(payload),
            "addLibraryRoot" => self.add_library_root(payload),
            "scanLibraryRoot" => self.scan_library_root(payload),
            "updateMovieMetadata" => self.update_movie_metadata(payload),
            "updateSeriesMetadata" => self.update_series_metadata(payload),
            "updateSeasonMetadata" => self.update_season_metadata(payload),
            "updateEpisodeMetadata" => self.update_episode_metadata(payload),
            "loadPlayerLibraries" => {
                self.graphql_authenticated(LOAD_PLAYER_LIBRARIES_QUERY, json!({}))
            }
            "loadRecommendations" => self.graphql_authenticated(volt_client_core::personalization::recommendations::RECOMMENDATIONS_QUERY, json!({"input":payload})),
            "recordRecommendationInteractions" => self.graphql_authenticated(volt_client_core::personalization::recommendations::RECOMMENDATION_INTERACTIONS_MUTATION, json!({"events":payload["events"]})),
            "loadRecommendationInsights" => self.graphql_authenticated(volt_client_core::personalization::recommendations::RECOMMENDATION_INSIGHTS_QUERY, json!({})),
            "loadRecommendationTarget" => self.graphql_authenticated(volt_client_core::personalization::recommendations::RECOMMENDATION_TARGET_QUERY, json!({"itemRef":payload["itemRef"]})),
            "loadDiscoveryCategories" => self.graphql_authenticated(volt_client_core::personalization::recommendations::DISCOVERY_CATEGORIES_QUERY, json!({"kind":payload["kind"]})),
            "loadDiscoveryCategory" => self.graphql_authenticated(volt_client_core::personalization::recommendations::DISCOVERY_CATEGORY_QUERY, json!({"kind":payload["kind"],"categoryId":payload["categoryId"]})),
            "loadDiscoveryNavigation" => self.graphql_authenticated(volt_client_core::personalization::recommendations::DISCOVERY_NAVIGATION_QUERY, json!({})),
            "loadDiscoveryCatalog" => self.graphql_authenticated(volt_client_core::personalization::recommendations::DISCOVERY_CATALOG_QUERY, json!({"kind":payload["kind"],"offset":payload["offset"]})),
            "loadDiscoveryHome" => self.graphql_authenticated(volt_client_core::personalization::recommendations::DISCOVERY_HOME_QUERY, json!({"kind":payload["kind"]})),
            "loadPlayerHome" => self.graphql_authenticated(LOAD_PLAYER_HOME_QUERY, json!({})),
            "loadPlayerLibrary" => self.load_player_library(payload),
            "loadPlayerSearch" => self.load_player_search(payload),
            "loadPlayerTitle" => self.load_player_title(payload),
            "loadPlayerSeason" => self.load_player_season(payload),
            "loadPlayableForWatch" => self.load_playable_for_watch(payload),
            "loadPrimaryArtwork" => self.load_primary_artwork(payload),
            "loadPrimaryArtworkForItem" => self.load_primary_artwork_for_item(payload),
            "loadPrimaryArtworkForPlayable" => self.load_primary_artwork_for_playable(payload),
            "loadPrimaryArtworkEventHistory" => self.load_primary_artwork_event_history(payload),
            "clearPrimaryArtwork" => self.clear_primary_artwork(payload),
            "loadSubtitles" => self.load_subtitles(payload),
            "loadTrickplayTiles" => self.load_trickplay_tiles(payload),
            "loadSeekArtifact" => self.load_seek_artifact(payload),
            "deleteSubtitleArtifact" => self.delete_subtitle_artifact(payload),
            "loadSeekArtifactCounts" => self.load_seek_artifact_counts(payload),
            "loadArtifactEventHistory" => self.load_artifact_event_history(payload),
            "derivePendingSubtitleArtifacts" => self.derive_pending_subtitle_artifacts(payload),
            "derivePendingSeekArtifacts" => self.derive_pending_seek_artifacts(payload),
            "derivePendingTrickplayArtifacts" => self.derive_pending_trickplay_artifacts(payload),
            "loadDisplayPreferences" => self.load_display_preferences(payload),
            "saveDisplayPreferences" => self.save_display_preferences(payload),
            "loadDisplayPreferencesEventHistory" => {
                self.load_display_preferences_event_history(payload)
            }
            "loadUserItemData" => self.load_user_item_data(payload),
            "loadUserItemDataForPlayable" => self.load_user_item_data_for_playable(payload),
            "loadUserItemDataEventHistory" => self.load_user_item_data_event_history(payload),
            "loadPlaybackBookmark" => self.load_playback_bookmark(payload),
            "loadPlaybackBookmarkForPlayable" => self.load_playback_bookmark_for_playable(payload),
            "loadPlaybackEventHistory" => self.load_playback_event_history(payload),
            "loadPlaybackBookmarkEventHistory" => {
                self.load_playback_bookmark_event_history(payload)
            }
            "setPlaybackBookmarkPositionForPlayable" => {
                self.set_playback_bookmark_position_for_playable(payload)
            }
            "setUserItemFavorite" => self.set_user_item_favorite(payload),
            "setUserItemFavoriteForPlayable" => self.set_user_item_favorite_for_playable(payload),
            "setUserItemPlayed" => self.set_user_item_played(payload),
            "setUserItemPlayedForPlayable" => self.set_user_item_played_for_playable(payload),
            "setUserItemRating" => self.set_user_item_rating(payload),
            "setUserItemRatingForPlayable" => self.set_user_item_rating_for_playable(payload),
            "loadWatch" => self.load_watch(payload),
            "playbackDecision" => self.playback_decision(payload),
            "loadActivePlaybackSessions" => self.load_active_playback_sessions(payload),
            "loadActivePlaybackSessionsForPlayable" => {
                self.load_active_playback_sessions_for_playable(payload)
            }
            "loadPlaybackSession" => self.load_playback_session(payload),
            "startPlayback" => self.start_playback(payload),
            "seekPlaybackSession" => self.seek_playback_session(payload),
            "reportPlaybackProgress" => self.report_playback_progress(payload),
            "pingPlaybackSession" => self.ping_playback_session(payload),
            "endPlaybackSession" => self.end_playback_session(payload),
            "ingestEvent" => self.ingest_event(payload),
            "loadEventHistory" => self.load_event_history(payload),
            "loadClientInvalidationHistory" => self.load_client_invalidation_history(payload),
            other => Err(native_error(
                NativeErrorKind::InvalidInput,
                format!("unknown native method `{other}`"),
            )),
        }
    }

    fn sign_in(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_public(SIGN_IN_MUTATION, json!({ "input": payload }))?;
        let session = data
            .get("signIn")
            .cloned()
            .context("missing signIn payload")?;
        self.apply_session_payload(&session, true)?;
        Ok(self.state()?.auth_snapshot.clone())
    }

    fn resolve_server(&self, payload: Value) -> Result<Value> {
        let input = required_string(&payload, "input")?;
        let candidates = normalize_host_input(&input)
            .map_err(|error| native_error(NativeErrorKind::InvalidInput, error.to_string()))?;
        let client_token = payload
            .get("clientToken")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let device_id = optional_str(&payload, "clientDeviceId");
        // Probe every candidate at once; the earliest-listed (preferred) one that
        // answers wins, so https is used whenever it works.
        let (sender, receiver) = std::sync::mpsc::channel();
        for (index, candidate) in candidates.iter().enumerate() {
            let sender = sender.clone();
            let http = self.http.clone();
            let candidate = candidate.clone();
            let client_token = client_token.clone();
            let device_id = device_id.clone();
            std::thread::spawn(move || {
                let result = probe_handshake(
                    &http,
                    &candidate,
                    client_token.as_deref(),
                    device_id.as_deref(),
                    Some(SERVER_PROBE_TIMEOUT),
                );
                let _ = sender.send((index, result));
            });
        }
        drop(sender);
        let mut results: Vec<Option<Result<Value>>> = candidates.iter().map(|_| None).collect();
        let mut grace_deadline: Option<std::time::Instant> = None;
        loop {
            let preferred_success = results.iter().position(|result| {
                result.as_ref().is_some_and(|result| result.is_ok())
            });
            if let Some(index) = preferred_success {
                let earlier_pending = results[..index].iter().any(Option::is_none);
                let grace_over = grace_deadline.is_some_and(|deadline| {
                    std::time::Instant::now() >= deadline
                });
                if !earlier_pending || grace_over {
                    break;
                }
                grace_deadline.get_or_insert_with(|| {
                    std::time::Instant::now() + SERVER_PROBE_PREFERENCE_GRACE
                });
            }
            let received = match grace_deadline {
                Some(deadline) => receiver
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())),
                None => receiver
                    .recv()
                    .map_err(|_| std::sync::mpsc::RecvTimeoutError::Disconnected),
            };
            match received {
                Ok((index, result)) => results[index] = Some(result),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let mut answered_but_not_volt = None;
        for (candidate, result) in candidates.iter().zip(results) {
            match result {
                Some(Ok(handshake)) => {
                    return Ok(json!({ "endpoint": candidate, "handshake": handshake }));
                }
                Some(Err(error)) if is_not_volt_error(&error) => {
                    answered_but_not_volt.get_or_insert_with(|| candidate.clone());
                }
                _ => {}
            }
        }
        match answered_but_not_volt {
            Some(endpoint) => Err(NativeCallError::new(
                NativeErrorKind::InvalidInput,
                format!("Not a VOLT server: {endpoint}"),
            )
            .with_code(Some(NOT_A_VOLT_SERVER_CODE.to_string()))
            .into_anyhow()),
            None => Err(NativeCallError::new(
                NativeErrorKind::Network,
                format!("Couldn't reach {}", candidates.join(" or ")),
            )
            .with_code(Some(SERVER_UNREACHABLE_CODE.to_string()))
            .into_anyhow()),
        }
    }

    fn handshake(&self, payload: Value) -> Result<Value> {
        let client_token = self.state()?.client_token.clone();
        let device_id = optional_str(&payload, "clientDeviceId");
        let handshake =
            self.fetch_handshake(self.endpoint(), client_token.as_deref(), device_id.as_deref())?;
        Ok(json!({ "endpoint": self.endpoint(), "handshake": handshake }))
    }

    fn fetch_handshake(
        &self,
        endpoint: &str,
        client_token: Option<&str>,
        client_device_id: Option<&str>,
    ) -> Result<Value> {
        probe_handshake(&self.http, endpoint, client_token, client_device_id, None)
    }

    fn set_client_token(&self, payload: Value) -> Result<Value> {
        let token = payload
            .get("clientToken")
            .and_then(Value::as_str)
            .filter(|token| !token.trim().is_empty())
            .map(ToString::to_string);
        self.state()?.client_token = token;
        Ok(json!({ "ok": true }))
    }

    fn request_client_authorization(&self, payload: Value) -> Result<Value> {
        let input = ClientAuthorizationInput {
            client_device_id: required_string(&payload, "clientDeviceId")?,
            name: required_string(&payload, "name")?,
            platform: required_string(&payload, "platform")?,
        };
        let data = self.graphql_public(REQUEST_CLIENT_AUTHORIZATION_MUTATION, input.variables())?;
        self.state()?.authorization_poll.reset();
        self.adopt_client_authorization(&data, "requestClientAuthorization")
    }

    fn client_authorization_status(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_public(
            CLIENT_AUTHORIZATION_STATUS_QUERY,
            json!({ "clientDeviceId": required_string(&payload, "clientDeviceId")? }),
        )?;
        self.adopt_client_authorization(&data, "clientAuthorizationStatus")
    }

    /// Decode an authorisation payload, keep any issued client token and
    /// attach the next poll delay (3 s backing off to 15 s).
    fn adopt_client_authorization(&self, data: &Value, field: &str) -> Result<Value> {
        let request = ClientAuthorizationRequest::from_graphql_data(data).ok_or_else(|| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL {field} payload was invalid"),
            )
        })?;
        let mut state = self.state()?;
        if let Some(token) = request
            .client_token
            .as_ref()
            .filter(|token| !token.trim().is_empty())
        {
            state.client_token = Some(token.clone());
        }
        let next_poll_delay_ms = state
            .authorization_poll
            .next_delay(Some(request.poll_after_seconds))
            .as_millis() as u64;
        let mut value = serde_json::to_value(&request).context("failed to encode request")?;
        value["nextPollDelayMs"] = json!(next_poll_delay_ms);
        Ok(value)
    }

    /// Admin-created account; unlike `createAccount` the admin stays signed in.
    fn admin_create_user(&self, payload: Value) -> Result<Value> {
        let role = optional_str(&payload, "role").unwrap_or_else(|| "USER".to_string());
        self.graphql_authenticated(
            CREATE_USER_MUTATION,
            json!({ "input": {
                "username": required_string(&payload, "username")?,
                "displayName": required_string(&payload, "displayName")?,
                "password": required_string(&payload, "password")?,
                "role": role,
            }}),
        )
    }

    /// Server identity plus metadata provider health. A provider error is
    /// reported next to the identity instead of failing the whole status.
    fn load_server_status(&self) -> Result<Value> {
        let identity = self.graphql_authenticated(SERVER_IDENTITY_QUERY, json!({}))?;
        let mut status = json!({
            "serverIdentity": identity.get("serverIdentity").cloned().unwrap_or(Value::Null),
            "metadataProviderStatus": Value::Null,
            "metadataProviderError": Value::Null,
        });
        match self.graphql_authenticated(LOAD_METADATA_PROVIDER_STATUS_QUERY, json!({})) {
            Ok(data) => {
                status["metadataProviderStatus"] =
                    data.get("metadataProviderStatus").cloned().unwrap_or(Value::Null);
            }
            Err(error) => status["metadataProviderError"] = json!(error.to_string()),
        }
        Ok(status)
    }

    fn create_account(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_public(CREATE_ACCOUNT_MUTATION, json!({ "input": payload }))?;
        let session = data
            .get("createAccount")
            .cloned()
            .context("missing createAccount payload")?;
        self.apply_session_payload(&session, true)?;
        Ok(self.state()?.auth_snapshot.clone())
    }

    fn bootstrap_owner(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_public(BOOTSTRAP_OWNER_MUTATION, json!({ "input": payload }))?;
        let session = data
            .get("bootstrapOwner")
            .cloned()
            .context("missing bootstrapOwner payload")?;
        self.apply_session_payload(&session, true)?;
        Ok(self.state()?.auth_snapshot.clone())
    }

    fn refresh_session(&self, payload: Value) -> Result<Value> {
        let refresh_token = payload
            .get("refreshToken")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| {
                self.state()
                    .ok()
                    .and_then(|state| state.refresh_token.as_ref().map(ToString::to_string))
            })
            .context("refreshToken is required")?;
        let data = self.graphql_public(
            REFRESH_SESSION_MUTATION,
            json!({ "input": { "refreshToken": refresh_token, "pin": payload.get("pin") } }),
        )?;
        let session = data
            .get("refreshSession")
            .cloned()
            .context("missing refreshSession payload")?;
        self.apply_session_payload(&session, true)?;
        Ok(self.state()?.auth_snapshot.clone())
    }

    fn sign_out(&self, payload: Value) -> Result<Value> {
        let session_id = payload.get("sessionId").cloned().unwrap_or(Value::Null);
        let data =
            self.graphql_authenticated(SIGN_OUT_MUTATION, json!({ "sessionId": session_id }));
        self.clear_session()?;
        data
    }

    fn change_my_password(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "currentPassword": required_string(&payload, "currentPassword")?,
            "newPassword": required_string(&payload, "newPassword")?,
        });
        let data =
            self.graphql_authenticated(CHANGE_MY_PASSWORD_MUTATION, json!({ "input": input }))?;
        let session = data
            .get("changeMyPassword")
            .cloned()
            .context("missing changeMyPassword payload")?;
        self.apply_session_payload(&session, true)?;
        Ok(self.state()?.auth_snapshot.clone())
    }

    fn rename_current_device(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            RENAME_CURRENT_DEVICE_MUTATION,
            json!({ "name": required_string(&payload, "name")? }),
        )?;
        DeviceSnapshot::from_rename_current_device_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL renameCurrentDevice payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_viewer(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_VIEWER_QUERY, json!({}))?;
        ViewerQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL viewer payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_current_session(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_CURRENT_SESSION_QUERY, json!({}))?;
        CurrentSessionSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL session payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_sessions(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_SESSIONS_QUERY, json!({}))?;
        SessionListSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL sessions payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_jobs(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_JOBS_QUERY,
            json!({
                "filter": payload.get("filter").cloned().unwrap_or(Value::Null),
                "page": payload.get("page").cloned().unwrap_or(Value::Null),
            }),
        )?;
        JobsSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL jobs payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_job_runs(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_JOB_RUNS_QUERY,
            json!({
                "filter": payload.get("filter").cloned().unwrap_or(Value::Null),
                "page": payload.get("page").cloned().unwrap_or(Value::Null),
            }),
        )?;
        JobRunsSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL jobRuns payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_job_run(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_JOB_RUN_QUERY,
            json!({ "id": required_string(&payload, "id")? }),
        )?;
        JobRunQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL jobRun payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn run_job_now(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            RUN_JOB_NOW_MUTATION,
            json!({ "id": required_string(&payload, "id")? }),
        )?;
        RunJobNowSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL runJobNow payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_collection(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            COLLECTION_QUERY,
            json!({ "id": required_string(&payload, "id")? }),
        )?;
        CollectionQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL collection payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_collections(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            COLLECTIONS_QUERY,
            json!({ "ownerUserId": payload.get("ownerUserId").cloned().unwrap_or(Value::Null) }),
        )?;
        CollectionsQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL collections payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_collections_containing_item(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            COLLECTIONS_CONTAINING_ITEM_QUERY,
            json!({ "itemId": required_string(&payload, "itemId")? }),
        )?;
        CollectionsContainingItemQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL collectionsContainingItem payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn create_collection(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            CREATE_COLLECTION_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        CreateCollectionSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL createCollection payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn add_collection_items(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            ADD_COLLECTION_ITEMS_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        AddCollectionItemsSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL addCollectionItems payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn remove_collection_items(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            REMOVE_COLLECTION_ITEMS_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        RemoveCollectionItemsSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL removeCollectionItems payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_playlist(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            PLAYLIST_QUERY,
            json!({ "id": required_string(&payload, "id")? }),
        )?;
        PlaylistQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL playlist payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_playlists(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            PLAYLISTS_QUERY,
            json!({ "ownerUserId": payload.get("ownerUserId").cloned().unwrap_or(Value::Null) }),
        )?;
        PlaylistsQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL playlists payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn create_playlist(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            CREATE_PLAYLIST_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        CreatePlaylistSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL createPlaylist payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn update_playlist(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            UPDATE_PLAYLIST_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        UpdatePlaylistSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL updatePlaylist payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn add_playlist_items(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            ADD_PLAYLIST_ITEMS_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        AddPlaylistItemsSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL addPlaylistItems payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn move_playlist_item(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            MOVE_PLAYLIST_ITEM_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        MovePlaylistItemSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL movePlaylistItem payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn remove_playlist_items(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            REMOVE_PLAYLIST_ITEMS_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        RemovePlaylistItemsSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL removePlaylistItems payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn update_playlist_share(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            UPDATE_PLAYLIST_SHARE_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        UpdatePlaylistShareSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL updatePlaylistShare payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn remove_playlist_share(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            REMOVE_PLAYLIST_SHARE_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        RemovePlaylistShareSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL removePlaylistShare payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_operations_dashboard(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_OPERATIONS_DASHBOARD_QUERY, json!({}))?;
        OperationsDashboardQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL operationsDashboard payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_event_log_stats(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_EVENT_LOG_STATS_QUERY, json!({}))?;
        EventLogStatsQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL eventLogStats payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_media_runtime_status(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_MEDIA_RUNTIME_STATUS_QUERY, json!({}))?;
        MediaRuntimeStatusQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL mediaRuntimeStatus payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_hardware_acceleration_status(&self) -> Result<Value> {
        let data =
            self.graphql_authenticated(LOAD_HARDWARE_ACCELERATION_STATUS_QUERY, json!({}))?;
        HardwareAccelerationStatusQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL hardwareAccelerationStatus payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn revalidate_hardware_acceleration(&self) -> Result<Value> {
        let data =
            self.graphql_authenticated(REVALIDATE_HARDWARE_ACCELERATION_MUTATION, json!({}))?;
        RevalidateHardwareAccelerationSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL revalidateHardwareAcceleration payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn set_hardware_acceleration_policy(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            SET_HARDWARE_ACCELERATION_POLICY_MUTATION,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        SetHardwareAccelerationPolicySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL setHardwareAccelerationPolicy payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_resource_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_RESOURCE_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        ResourceHistoryQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL resourceHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_request_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_REQUEST_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        RequestHistoryQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL requestHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_search(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            SEARCH_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        SearchQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL search payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_search_status(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_SEARCH_STATUS_QUERY, json!({}))?;
        SearchStatusQuerySnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL searchStatus payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_current_device(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_CURRENT_DEVICE_QUERY, json!({}))?;
        CurrentDeviceSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL currentDevice payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_devices(&self) -> Result<Value> {
        let data = self.graphql_authenticated(LOAD_DEVICES_QUERY, json!({}))?;
        DeviceListSnapshot::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL devices payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn set_device_custom_name(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "deviceId": required_string(&payload, "deviceId")?,
            "customName": payload.get("customName").cloned().unwrap_or(Value::Null),
        });
        let data =
            self.graphql_authenticated(SET_DEVICE_CUSTOM_NAME_MUTATION, json!({ "input": input }))?;
        DeviceSnapshot::from_set_custom_name_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL setDeviceCustomName payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn update_device_capabilities(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "deviceId": required_string(&payload, "deviceId")?,
            "capabilities": payload
                .get("capabilities")
                .cloned()
                .context("capabilities is required")?,
        });
        let data = self.graphql_authenticated(
            UPDATE_DEVICE_CAPABILITIES_MUTATION,
            json!({ "input": input }),
        )?;
        DeviceSnapshot::from_update_capabilities_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL updateDeviceCapabilities payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_library_ingest_candidates(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_LIBRARY_INGEST_CANDIDATES_QUERY,
            json!({
                "rootId": payload.get("rootId").cloned().unwrap_or(Value::Null),
                "page": payload.get("page").cloned().unwrap_or(Value::Null),
            }),
        )
    }

    fn load_library_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LIBRARY_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        LibraryEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL libraryEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_artifact_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            ARTIFACT_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        ArtifactEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL artifactEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_primary_artwork_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            PRIMARY_ARTWORK_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        PrimaryArtworkEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL primaryArtworkEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_collection_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            COLLECTION_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        CollectionEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL collectionEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_device_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            DEVICE_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        DeviceEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL deviceEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_session_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            SESSION_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        SessionEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL sessionEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_job_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            JOB_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        JobEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL jobEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_operations_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            OPERATIONS_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        OperationsEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL operationsEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_display_preferences_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        DisplayPreferencesEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL displayPreferencesEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_user_item_data_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            USER_ITEM_DATA_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        UserItemDataEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL userItemDataEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_playlist_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            PLAYLIST_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        PlaylistEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL playlistEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn add_library_root(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "name": required_string(&payload, "name")?,
            "path": required_string(&payload, "path")?,
            "collectionType": payload.get("collectionType").cloned().unwrap_or(Value::Null),
        });
        self.graphql_authenticated(ADD_LIBRARY_ROOT_MUTATION, json!({ "input": input }))
    }

    fn scan_library_root(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            SCAN_LIBRARY_ROOT_MUTATION,
            json!({ "rootId": required_string(&payload, "rootId")? }),
        )
    }

    fn update_movie_metadata(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            UPDATE_MOVIE_METADATA_MUTATION,
            json!({
                "movieId": required_string(&payload, "movieId")?,
                "input": payload.get("input").cloned().context("input is required")?,
            }),
        )
    }

    fn update_series_metadata(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            UPDATE_SERIES_METADATA_MUTATION,
            json!({
                "seriesId": required_string(&payload, "seriesId")?,
                "input": payload.get("input").cloned().context("input is required")?,
            }),
        )
    }

    fn update_season_metadata(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            UPDATE_SEASON_METADATA_MUTATION,
            json!({
                "seasonId": required_string(&payload, "seasonId")?,
                "input": payload.get("input").cloned().context("input is required")?,
            }),
        )
    }

    fn update_episode_metadata(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            UPDATE_EPISODE_METADATA_MUTATION,
            json!({
                "episodeId": required_string(&payload, "episodeId")?,
                "input": payload.get("input").cloned().context("input is required")?,
            }),
        )
    }

    fn load_player_library(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_PLAYER_LIBRARY_QUERY,
            json!({
                "slug": required_string(&payload, "slug")?,
                "page": payload.get("page").cloned().unwrap_or(Value::Null),
            }),
        )
    }

    fn load_player_search(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_PLAYER_SEARCH_QUERY,
            json!({
                "query": required_string(&payload, "query")?,
                "page": payload.get("page").cloned().unwrap_or(Value::Null),
            }),
        )
    }

    fn load_player_title(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_PLAYER_TITLE_QUERY,
            json!({
                "librarySlug": required_string(&payload, "librarySlug")?,
                "titleSlug": required_string(&payload, "titleSlug")?,
            }),
        )
    }

    fn load_player_season(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_PLAYER_SEASON_QUERY,
            json!({
                "librarySlug": required_string(&payload, "librarySlug")?,
                "titleSlug": required_string(&payload, "titleSlug")?,
                "seasonSlug": required_string(&payload, "seasonSlug")?,
            }),
        )
    }

    fn load_playable_for_watch(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_PLAYABLE_FOR_WATCH_QUERY,
            json!({ "playableRef": required_string(&payload, "playableRef")? }),
        )
    }

    fn load_primary_artwork(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_PRIMARY_ARTWORK_QUERY,
            json!({ "itemId": required_string(&payload, "itemId")? }),
        )
    }

    fn load_primary_artwork_for_item(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY,
            json!({ "itemRef": required_string(&payload, "itemRef")? }),
        )
    }

    fn load_primary_artwork_for_playable(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY,
            json!({ "playableRef": required_string(&payload, "playableRef")? }),
        )
    }

    fn clear_primary_artwork(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            CLEAR_PRIMARY_ARTWORK_MUTATION,
            json!({ "itemId": required_string(&payload, "itemId")? }),
        )
    }

    fn load_subtitles(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_SUBTITLES_QUERY,
            json!({ "itemId": required_string(&payload, "itemId")? }),
        )
    }

    fn load_trickplay_tiles(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_TRICKPLAY_TILES_QUERY,
            json!({
                "itemId": required_string(&payload, "itemId")?,
                "mediaSourceId": payload.get("mediaSourceId").cloned().unwrap_or(Value::Null),
                "width": required_u64(&payload, "width")?,
            }),
        )
    }

    fn load_seek_artifact(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_SEEK_ARTIFACT_QUERY,
            json!({
                "itemId": required_string(&payload, "itemId")?,
                "mediaSourceId": payload.get("mediaSourceId").cloned().unwrap_or(Value::Null),
            }),
        )
    }

    fn delete_subtitle_artifact(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            DELETE_SUBTITLE_ARTIFACT_MUTATION,
            json!({
                "input": {
                    "itemId": required_string(&payload, "itemId")?,
                    "streamIndex": required_u64(&payload, "streamIndex")?,
                }
            }),
        )
    }

    fn load_seek_artifact_counts(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            LOAD_SEEK_ARTIFACT_COUNTS_QUERY,
            json!({ "rootId": payload.get("rootId").cloned().unwrap_or(Value::Null) }),
        )
    }

    fn derive_pending_subtitle_artifacts(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION,
            json!({ "limit": payload.get("limit").cloned().unwrap_or(Value::Null) }),
        )
    }

    fn derive_pending_seek_artifacts(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION,
            json!({ "limit": payload.get("limit").cloned().unwrap_or(Value::Null) }),
        )
    }

    fn derive_pending_trickplay_artifacts(&self, payload: Value) -> Result<Value> {
        self.graphql_authenticated(
            DERIVE_PENDING_TRICKPLAY_ARTIFACTS_MUTATION,
            json!({ "limit": payload.get("limit").cloned().unwrap_or(Value::Null) }),
        )
    }

    fn load_user_item_data(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_USER_ITEM_DATA_QUERY,
            json!({ "itemRef": required_string(&payload, "itemRef")? }),
        )?;
        UserItemDataSnapshot::from_user_item_data_graphql_data(&data)
            .context("decode userItemData")?;
        Ok(data)
    }

    fn load_user_item_data_for_playable(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_USER_ITEM_DATA_FOR_PLAYABLE_QUERY,
            json!({ "playableRef": required_string(&payload, "playableRef")? }),
        )?;
        UserItemDataSnapshot::from_user_item_data_for_playable_graphql_data(&data)
            .context("decode userItemDataForPlayable")?;
        Ok(data)
    }

    fn load_display_preferences(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_DISPLAY_PREFERENCES_QUERY,
            json!({
                "displayPreferencesId": required_string(&payload, "displayPreferencesId")?,
                "client": required_string(&payload, "client")?,
            }),
        )?;
        DisplayPreferencesSnapshot::from_display_preferences_graphql_data(&data)
            .context("decode displayPreferences")?;
        Ok(data)
    }

    fn save_display_preferences(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            SAVE_DISPLAY_PREFERENCES_MUTATION,
            json!({ "input": payload.get("input").cloned().context("input is required")? }),
        )?;
        DisplayPreferencesSnapshot::from_save_graphql_data(&data)
            .context("decode saveDisplayPreferences")?;
        Ok(data)
    }

    fn load_playback_bookmark(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_PLAYBACK_BOOKMARK_QUERY,
            json!({ "mediaId": required_string(&payload, "mediaId")? }),
        )?;
        PlaybackBookmarkSnapshot::from_playback_bookmark_graphql_data(&data)
            .context("decode playbackBookmark")?;
        Ok(data)
    }

    fn load_playback_bookmark_for_playable(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            LOAD_PLAYBACK_BOOKMARK_FOR_PLAYABLE_QUERY,
            json!({ "playableRef": required_string(&payload, "playableRef")? }),
        )?;
        PlaybackBookmarkSnapshot::from_playback_bookmark_for_playable_graphql_data(&data)
            .context("decode playbackBookmarkForPlayable")?;
        Ok(data)
    }

    fn load_playback_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            PLAYBACK_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        PlaybackEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL playbackEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn load_playback_bookmark_event_history(&self, payload: Value) -> Result<Value> {
        let data = self.graphql_authenticated(
            PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY,
            json!({ "input": payload.get("input").cloned().unwrap_or(payload) }),
        )?;
        PlaybackBookmarkEventHistoryBatch::from_graphql_data(&data).map_err(|error| {
            native_error(
                NativeErrorKind::Decode,
                format!("GraphQL playbackBookmarkEventHistory payload was invalid: {error}"),
            )
        })?;
        Ok(data)
    }

    fn set_playback_bookmark_position_for_playable(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "playableRef": required_string(&payload, "playableRef")?,
            "positionMs": required_u64(&payload, "positionMs")?,
        });
        let data = self.graphql_authenticated(
            SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION,
            json!({ "input": input }),
        )?;
        PlaybackBookmarkSnapshot::from_set_position_for_playable_graphql_data(&data)
            .context("decode setPlaybackBookmarkPositionForPlayable")?;
        Ok(data)
    }

    fn set_user_item_favorite(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "itemRef": required_string(&payload, "itemRef")?,
            "isFavorite": required_bool(&payload, "isFavorite")?,
        });
        let data =
            self.graphql_authenticated(SET_USER_ITEM_FAVORITE_MUTATION, json!({ "input": input }))?;
        UserItemDataSnapshot::from_set_favorite_graphql_data(&data)
            .context("decode setUserItemFavorite")?;
        Ok(data)
    }

    fn set_user_item_favorite_for_playable(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "playableRef": required_string(&payload, "playableRef")?,
            "isFavorite": required_bool(&payload, "isFavorite")?,
        });
        let data = self.graphql_authenticated(
            SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION,
            json!({ "input": input }),
        )?;
        UserItemDataSnapshot::from_set_favorite_for_playable_graphql_data(&data)
            .context("decode setUserItemFavoriteForPlayable")?;
        Ok(data)
    }

    fn set_user_item_played(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "itemRef": required_string(&payload, "itemRef")?,
            "played": required_bool(&payload, "played")?,
            "lastPlayedAtMs": optional_u64_value(&payload, "lastPlayedAtMs")?,
        });
        let data =
            self.graphql_authenticated(SET_USER_ITEM_PLAYED_MUTATION, json!({ "input": input }))?;
        UserItemDataSnapshot::from_set_played_graphql_data(&data)
            .context("decode setUserItemPlayed")?;
        Ok(data)
    }

    fn set_user_item_played_for_playable(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "playableRef": required_string(&payload, "playableRef")?,
            "played": required_bool(&payload, "played")?,
            "lastPlayedAtMs": optional_u64_value(&payload, "lastPlayedAtMs")?,
        });
        let data = self.graphql_authenticated(
            SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION,
            json!({ "input": input }),
        )?;
        UserItemDataSnapshot::from_set_played_for_playable_graphql_data(&data)
            .context("decode setUserItemPlayedForPlayable")?;
        Ok(data)
    }

    fn set_user_item_rating(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "itemRef": required_string(&payload, "itemRef")?,
            "personalRating": optional_f64_value(&payload, "personalRating")?,
        });
        let data =
            self.graphql_authenticated(SET_USER_ITEM_RATING_MUTATION, json!({ "input": input }))?;
        UserItemDataSnapshot::from_set_rating_graphql_data(&data)
            .context("decode setUserItemRating")?;
        Ok(data)
    }

    fn set_user_item_rating_for_playable(&self, payload: Value) -> Result<Value> {
        let input = json!({
            "playableRef": required_string(&payload, "playableRef")?,
            "personalRating": optional_f64_value(&payload, "personalRating")?,
        });
        let data = self.graphql_authenticated(
            SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION,
            json!({ "input": input }),
        )?;
        UserItemDataSnapshot::from_set_rating_for_playable_graphql_data(&data)
            .context("decode setUserItemRatingForPlayable")?;
        Ok(data)
    }

    fn playback_decision(&self, input: Value) -> Result<Value> {
        self.graphql_authenticated(PLAYBACK_DECISION_QUERY, json!({ "input": input }))
    }

    fn load_active_playback_sessions(&self, input: Value) -> Result<Value> {
        let data = self.graphql_authenticated(ACTIVE_PLAYBACK_SESSIONS_QUERY, input)?;
        ActivePlaybackSessionSnapshot::from_active_sessions_graphql_data(&data)
            .map_err(|error| anyhow!(error))?;
        Ok(data)
    }

    fn load_active_playback_sessions_for_playable(&self, input: Value) -> Result<Value> {
        let data =
            self.graphql_authenticated(ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY, input)?;
        ActivePlaybackSessionSnapshot::from_active_sessions_for_playable_graphql_data(&data)
            .map_err(|error| anyhow!(error))?;
        Ok(data)
    }

    fn load_playback_session(&self, input: Value) -> Result<Value> {
        let data = self.graphql_authenticated(PLAYBACK_SESSION_QUERY, input)?;
        if data
            .get("playbackSession")
            .is_some_and(|value| value.is_null())
        {
            return Ok(data);
        }
        PlaybackSessionSnapshot::from_playback_session_graphql_data(&data)
            .map_err(|error| anyhow!(error))?;
        Ok(data)
    }

    fn start_playback(&self, input: Value) -> Result<Value> {
        let mut data =
            self.graphql_authenticated(START_PLAYBACK_MUTATION, json!({ "input": input }))?;
        absolutize_playback_payload(self.endpoint(), data.get_mut("startPlayback"));
        PlaybackControlPayloadSnapshot::from_start_graphql_data(&data)
            .map_err(|error| anyhow!(error))?;
        Ok(data)
    }

    fn seek_playback_session(&self, input: Value) -> Result<Value> {
        let mut data =
            self.graphql_authenticated(SEEK_PLAYBACK_MUTATION, json!({ "input": input }))?;
        absolutize_playback_payload(self.endpoint(), data.get_mut("seekPlaybackSession"));
        PlaybackControlPayloadSnapshot::from_seek_graphql_data(&data)
            .map_err(|error| anyhow!(error))?;
        Ok(data)
    }

    fn report_playback_progress(&self, input: Value) -> Result<Value> {
        let data = self
            .graphql_authenticated(REPORT_PLAYBACK_PROGRESS_MUTATION, json!({ "input": input }))?;
        PlaybackSessionSnapshot::from_report_progress_graphql_data(&data)
            .map_err(|error| anyhow!(error))?;
        Ok(data)
    }

    fn ping_playback_session(&self, input: Value) -> Result<Value> {
        let data =
            self.graphql_authenticated(PING_PLAYBACK_SESSION_MUTATION, json!({ "input": input }))?;
        PlaybackSessionSnapshot::from_ping_graphql_data(&data).map_err(|error| anyhow!(error))?;
        Ok(data)
    }

    fn end_playback_session(&self, input: Value) -> Result<Value> {
        let data =
            self.graphql_authenticated(END_PLAYBACK_SESSION_MUTATION, json!({ "input": input }))?;
        PlaybackSessionSnapshot::from_end_graphql_data(&data).map_err(|error| anyhow!(error))?;
        Ok(data)
    }

    fn load_watch(&self, payload: Value) -> Result<Value> {
        let playable_ref = required_string(&payload, "playableRef")?;
        let start_mode = payload
            .get("startMode")
            .and_then(Value::as_str)
            .unwrap_or("resume");
        let requested_start_position_ms = payload.get("startPositionMs").and_then(Value::as_u64);
        let selected_audio_track_index = payload.get("selectedAudioTrackIndex").cloned();
        let selected_subtitle_track_index = payload.get("selectedSubtitleTrackIndex").cloned();
        let playback_profile = payload
            .get("playbackProfile")
            .cloned()
            .unwrap_or_else(native_playback_profile);

        let playable_data = self.load_playable_for_watch(json!({ "playableRef": playable_ref }))?;
        let playable_snapshot = PlayableForWatchSnapshot::from_graphql_data(&playable_data)
            .map_err(|error| anyhow!(error))?;
        let playable = PlayableForWatchSnapshot::graphql_value(&playable_data)
            .map_err(|error| anyhow!(error))?
            .clone();
        let decision_input = json!({
            "mediaId": playable_snapshot.media_id,
            "playbackProfile": playback_profile,
            "selectedAudioTrackIndex": selected_audio_track_index.unwrap_or(Value::Null),
            "selectedSubtitleTrackIndex": selected_subtitle_track_index.unwrap_or(Value::Null),
        });
        let decision_data = self.playback_decision(decision_input)?;
        let decision_snapshot = PlaybackDecisionSnapshot::from_graphql_data(&decision_data)
            .map_err(|error| anyhow!(error))?;
        let decision = PlaybackDecisionSnapshot::graphql_value(&decision_data)
            .map_err(|error| anyhow!(error))?
            .clone();
        let start_position_ms =
            resolve_watch_start_position_ms(requested_start_position_ms, start_mode, &playable);
        let playback_data = self.start_playback(json!({
            "decisionId": decision_snapshot.id,
            "startPositionMs": start_position_ms,
        }))?;
        let _playback_snapshot =
            PlaybackControlPayloadSnapshot::from_start_graphql_data(&playback_data)
                .map_err(|error| anyhow!(error))?;
        let playback = PlaybackControlPayloadSnapshot::start_graphql_value(&playback_data)
            .map_err(|error| anyhow!(error))?
            .clone();
        let stream = playback_stream(self.endpoint(), &playback)?;

        Ok(json!({
            "playable": playable,
            "decision": decision,
            "playback": playback,
            "stream": stream,
        }))
    }

    fn ingest_event(&self, payload: Value) -> Result<Value> {
        let snapshot =
            serde_json::from_value::<EventEnvelopeSnapshot>(payload).map_err(|error| {
                native_error(
                    NativeErrorKind::Decode,
                    format!("native event payload was invalid: {error}"),
                )
            })?;
        let event = snapshot
            .try_into()
            .map_err(|error: EventEnvelopeSnapshotError| {
                native_error(
                    NativeErrorKind::Decode,
                    format!("native event envelope was invalid: {error}"),
                )
            })?;
        let mut projection = self.projection()?;
        let mut runtime = self.runtime()?;
        let invalidated_scopes = projection.apply_to_runtime(event, &mut runtime);

        Ok(json!({
            "invalidatedScopes": invalidated_scopes,
            "retainedEventCount": projection.len(),
            "connectionSnapshot": runtime.connection_snapshot(),
        }))
    }

    fn load_event_history(&self, payload: Value) -> Result<Value> {
        let after_sequence = match payload.get("afterSequence") {
            Some(Value::Null) | None => self.projection()?.latest_sequence().unwrap_or(0),
            Some(value) => value.as_u64().ok_or_else(|| {
                native_error(
                    NativeErrorKind::InvalidInput,
                    "afterSequence must be an integer",
                )
            })?,
        };
        let data = self.graphql_authenticated(
            EVENT_HISTORY_QUERY,
            event_history_variables(
                after_sequence,
                payload.get("limit").cloned().unwrap_or(Value::Null),
            ),
        )?;
        let (event_history, events) = EventHistoryBatch::from_graphql_data(&data)
            .map_err(|error| {
                native_error(
                    NativeErrorKind::Decode,
                    format!("GraphQL eventHistory payload was invalid: {error}"),
                )
            })?
            .into_parts();

        let mut projection = self.projection()?;
        let mut runtime = self.runtime()?;
        let invalidated_scopes = projection.apply_all_to_runtime(events, &mut runtime);

        Ok(json!({
            "eventHistory": event_history,
            "afterSequence": after_sequence,
            "latestSequence": projection.latest_sequence(),
            "invalidatedScopes": invalidated_scopes,
            "retainedEventCount": projection.len(),
            "connectionSnapshot": runtime.connection_snapshot(),
        }))
    }

    fn load_client_invalidation_history(&self, payload: Value) -> Result<Value> {
        let after_sequence = match payload.get("afterSequence") {
            Some(Value::Null) | None => self.projection()?.latest_sequence().unwrap_or(0),
            Some(value) => value.as_u64().ok_or_else(|| {
                native_error(
                    NativeErrorKind::InvalidInput,
                    "afterSequence must be an integer",
                )
            })?,
        };
        let data = self.graphql_authenticated(
            CLIENT_INVALIDATION_HISTORY_QUERY,
            event_history_variables(
                after_sequence,
                payload.get("limit").cloned().unwrap_or(Value::Null),
            ),
        )?;
        let (client_invalidation_history, invalidations) =
            ClientInvalidationHistoryBatch::from_graphql_data(&data)
                .map_err(|error| {
                    native_error(
                        NativeErrorKind::Decode,
                        format!("GraphQL clientInvalidationHistory payload was invalid: {error}"),
                    )
                })?
                .into_parts();

        let mut projection = self.projection()?;
        let mut runtime = self.runtime()?;
        let invalidated_scopes =
            projection.apply_client_invalidations_to_runtime(invalidations, &mut runtime);

        Ok(json!({
            "clientInvalidationHistory": client_invalidation_history,
            "afterSequence": after_sequence,
            "latestSequence": projection.latest_sequence(),
            "invalidatedScopes": invalidated_scopes,
            "retainedEventCount": projection.len(),
            "connectionSnapshot": runtime.connection_snapshot(),
        }))
    }

    fn graphql_public(&self, query: &str, variables: Value) -> Result<Value> {
        self.graphql(query, variables, None)
    }

    fn graphql_authenticated(&self, query: &str, variables: Value) -> Result<Value> {
        let access_token = self.current_access_token()?;
        match self.graphql(query, variables.clone(), Some(&access_token)) {
            Ok(data) => Ok(data),
            Err(error) if is_refreshable_auth_error(&error) && self.has_refresh_token()? => {
                self.refresh_session(Value::Null)?;
                let access_token = self.current_access_token()?;
                self.graphql(query, variables, Some(&access_token))
            }
            Err(error) => Err(error),
        }
    }

    fn graphql(&self, query: &str, variables: Value, access_token: Option<&str>) -> Result<Value> {
        let mut request = self
            .http
            .post(format!("{}/graphql", self.endpoint()))
            .json(&json!({ "query": query, "variables": variables }));
        if let Some(access_token) = access_token {
            request = request.bearer_auth(access_token);
        }
        if let Some(client_token) = self.state()?.client_token.clone() {
            request = request.header(CLIENT_TOKEN_HEADER, client_token);
        }

        let response = request.send().map_err(graphql_transport_error)?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            // Distinguish "this install is not authorised" from an expired
            // user session: only the latter may be refreshed.
            let body = response.text().unwrap_or_default();
            let code = if body.contains(CLIENT_NOT_AUTHORIZED_CODE) {
                Some(CLIENT_NOT_AUTHORIZED_CODE.to_string())
            } else {
                serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|body| body.get("errors").and_then(Value::as_array).cloned())
                    .and_then(|errors| graphql_error_code(&errors))
            };
            return Err(NativeCallError::new(
                NativeErrorKind::Auth,
                "GraphQL request returned HTTP 401 Unauthorized",
            )
            .with_code(code)
            .with_status_code(401)
            .into_anyhow());
        }
        let envelope = response
            .error_for_status()
            .map_err(graphql_http_error)?
            .json::<Value>()
            .map_err(|error| {
                native_error(
                    NativeErrorKind::Decode,
                    format!("GraphQL response was not JSON: {error}"),
                )
            })?;
        if let Some(errors) = envelope.get("errors").and_then(Value::as_array)
            && !errors.is_empty()
        {
            return Err(graphql_errors_error(errors));
        }
        let mut data = envelope.get("data").cloned().unwrap_or(Value::Null);
        absolutize_artwork(&mut data, self.endpoint());
        Ok(data)
    }

    fn endpoint(&self) -> &str {
        self.core.endpoint().trim_end_matches('/')
    }

    fn apply_session_payload(&self, payload: &Value, allow_refresh_token: bool) -> Result<()> {
        let snapshot = native_session_snapshot(payload, allow_refresh_token)?;
        let mut state = self.state()?;
        state.access_token = Some(snapshot.access_token);
        state.refresh_token = snapshot.refresh_token;
        state.auth_snapshot = snapshot.auth_snapshot;
        Ok(())
    }

    /// Forget the user session. The client token stays: it authorises the
    /// install, and signing one account out must not un-pair the device.
    fn clear_session(&self) -> Result<()> {
        let mut state = self.state()?;
        let client_token = state.client_token.take();
        *state = NativeState::default();
        state.client_token = client_token;
        Ok(())
    }

    fn current_access_token(&self) -> Result<String> {
        self.state()?
            .access_token
            .clone()
            .ok_or_else(|| native_error(NativeErrorKind::Auth, "runtime is not authenticated"))
    }

    fn has_refresh_token(&self) -> Result<bool> {
        Ok(self
            .state()?
            .refresh_token
            .as_ref()
            .is_some_and(|token| !token.trim().is_empty()))
    }

    fn state(&self) -> Result<std::sync::MutexGuard<'_, NativeState>> {
        self.state
            .lock()
            .map_err(|_| anyhow!("native runtime state lock was poisoned"))
    }

    fn runtime(&self) -> Result<std::sync::MutexGuard<'_, RuntimeCore>> {
        self.runtime
            .lock()
            .map_err(|_| anyhow!("native runtime core lock was poisoned"))
    }

    fn projection(&self) -> Result<std::sync::MutexGuard<'_, ProjectionState>> {
        self.projection
            .lock()
            .map_err(|_| anyhow!("native projection state lock was poisoned"))
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn volt_native_abi_version() -> u32 {
    VOLT_NATIVE_ABI_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn volt_native_runtime_new(endpoint: *const c_char) -> *mut VoltNativeRuntime {
    let result = c_str(endpoint)
        .and_then(|endpoint| VoltNativeRuntime::new(endpoint.to_string()))
        .map(Box::new);
    match result {
        Ok(runtime) => Box::into_raw(runtime),
        Err(_) => ptr::null_mut(),
    }
}

/// Frees a runtime made by [`volt_native_runtime_new`]. Null is ignored.
///
/// # Safety
///
/// `runtime` must be null or a pointer returned by [`volt_native_runtime_new`] that has not
/// been freed yet. No call may still be using it, and it must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn volt_native_runtime_free(runtime: *mut VoltNativeRuntime) {
    if runtime.is_null() {
        return;
    }
    unsafe {
        drop(Box::from_raw(runtime));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn volt_native_call(
    runtime: *mut VoltNativeRuntime,
    method: *const c_char,
    payload_json: *const c_char,
) -> *mut c_char {
    let response = runtime_ref(runtime)
        .and_then(|runtime| {
            let method = c_str(method)?;
            let payload = optional_json_payload(payload_json)?;
            runtime.call(method, payload)
        })
        .map(|data| json!({ "ok": true, "data": data }))
        .unwrap_or_else(|error| {
            json!({
                "ok": false,
                "error": native_error_payload(&error),
            })
        });
    json_to_c_string(&response)
}

/// Frees a string returned by [`volt_native_call`]. Null is ignored.
///
/// # Safety
///
/// `value` must be null or a pointer returned by [`volt_native_call`] that has not been
/// freed yet and whose length was not changed. It must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn volt_native_string_free(value: *mut c_char) {
    if value.is_null() {
        return;
    }
    unsafe {
        drop(CString::from_raw(value));
    }
}

fn runtime_ref<'a>(runtime: *mut VoltNativeRuntime) -> Result<&'a VoltNativeRuntime> {
    if runtime.is_null() {
        return Err(native_error(
            NativeErrorKind::InvalidInput,
            "native runtime pointer is null",
        ));
    }
    Ok(unsafe { &*runtime })
}

fn c_str<'a>(value: *const c_char) -> Result<&'a str> {
    if value.is_null() {
        return Err(native_error(
            NativeErrorKind::InvalidInput,
            "C string pointer is null",
        ));
    }
    unsafe { CStr::from_ptr(value) }.to_str().map_err(|error| {
        native_error(
            NativeErrorKind::InvalidInput,
            format!("C string was not valid UTF-8: {error}"),
        )
    })
}

fn optional_json_payload(payload_json: *const c_char) -> Result<Value> {
    if payload_json.is_null() {
        return Ok(Value::Null);
    }
    let payload = c_str(payload_json)?;
    if payload.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(payload).map_err(|error| {
        native_error(
            NativeErrorKind::Decode,
            format!("native call payload was not valid JSON: {error}"),
        )
    })
}

fn json_to_c_string(value: &Value) -> *mut c_char {
    let mut encoded = value.to_string();
    encoded.retain(|character| character != '\0');
    CString::new(encoded)
        .map(CString::into_raw)
        .unwrap_or(ptr::null_mut())
}

fn normalize_endpoint(endpoint: &str) -> Result<String> {
    let endpoint = endpoint.trim().trim_end_matches('/').to_string();
    if endpoint.is_empty() {
        return Err(native_error(
            NativeErrorKind::InvalidInput,
            "endpoint is required",
        ));
    }
    Ok(endpoint)
}

fn required_string(value: &Value, key: &str) -> Result<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(ToString::to_string)
        .ok_or_else(|| native_error(NativeErrorKind::InvalidInput, format!("{key} is required")))
}

fn required_bool(value: &Value, key: &str) -> Result<bool> {
    value
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| native_error(NativeErrorKind::InvalidInput, format!("{key} is required")))
}

fn required_u64(value: &Value, key: &str) -> Result<u64> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| native_error(NativeErrorKind::InvalidInput, format!("{key} is required")))
}

fn optional_f64_value(value: &Value, key: &str) -> Result<Value> {
    match value.get(key) {
        Some(Value::Null) => Ok(Value::Null),
        Some(value) => value.as_f64().map(|rating| json!(rating)).ok_or_else(|| {
            native_error(
                NativeErrorKind::InvalidInput,
                format!("{key} must be a number or null"),
            )
        }),
        None => Err(native_error(
            NativeErrorKind::InvalidInput,
            format!("{key} is required"),
        )),
    }
}

fn optional_u64_value(value: &Value, key: &str) -> Result<Value> {
    match value.get(key) {
        Some(Value::Null) | None => Ok(Value::Null),
        Some(value) => value.as_u64().map(|number| json!(number)).ok_or_else(|| {
            native_error(
                NativeErrorKind::InvalidInput,
                format!("{key} must be an unsigned integer or null"),
            )
        }),
    }
}

fn native_error(kind: NativeErrorKind, message: impl Into<String>) -> anyhow::Error {
    NativeCallError::new(kind, message).into_anyhow()
}

fn native_error_payload(error: &anyhow::Error) -> Value {
    if let Some(error) = error.downcast_ref::<NativeCallError>() {
        let mut payload = json!({
            "message": error.message.as_str(),
            "kind": error.kind.as_str(),
            "retryable": error.retryable(),
        });
        if let Some(code) = error.code.as_deref() {
            payload["code"] = json!(code);
        }
        if let Some(status_code) = error.status_code {
            payload["statusCode"] = json!(status_code);
        }
        return payload;
    }

    json!({
        "message": error.to_string(),
        "kind": NativeErrorKind::Unknown.as_str(),
        "retryable": false,
    })
}

fn graphql_errors_message(errors: &[Value]) -> String {
    errors
        .iter()
        .filter_map(|error| error.get("message").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("; ")
}

fn graphql_errors_error(errors: &[Value]) -> anyhow::Error {
    let message = graphql_errors_message(errors);
    let message = if message.trim().is_empty() {
        "GraphQL request failed".to_string()
    } else {
        message
    };
    let code = graphql_error_code(errors);
    let kind = match code.as_deref() {
        Some("FORBIDDEN" | "UNAUTHENTICATED" | CLIENT_NOT_AUTHORIZED_CODE) => NativeErrorKind::Auth,
        _ => NativeErrorKind::Graphql,
    };
    NativeCallError::new(kind, message)
        .with_code(code)
        .into_anyhow()
}

fn is_refreshable_auth_error(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<NativeCallError>()
        .is_some_and(|error| {
            error.kind == NativeErrorKind::Auth
                && error.code.as_deref() != Some(CLIENT_NOT_AUTHORIZED_CODE)
                && (error.code.as_deref() == Some("UNAUTHENTICATED")
                    || error.status_code == Some(reqwest::StatusCode::UNAUTHORIZED.as_u16()))
        })
}

const NOT_A_VOLT_SERVER_CODE: &str = "NOT_A_VOLT_SERVER";
const CLIENT_DEVICE_ID_HEADER: &str = "X-Volt-Client-Device-Id";

fn optional_str(payload: &Value, key: &str) -> Option<String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(ToString::to_string)
}
const SERVER_UNREACHABLE_CODE: &str = "SERVER_UNREACHABLE";

fn is_not_volt_error(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<NativeCallError>()
        .is_some_and(|error| error.code.as_deref() == Some(NOT_A_VOLT_SERVER_CODE))
}

/// Fetches and validates `/api/volt/handshake`. Without a token, the device id lets
/// the server report this client's own pending/denied state instead of `required`.
fn probe_handshake(
    http: &reqwest::blocking::Client,
    endpoint: &str,
    client_token: Option<&str>,
    client_device_id: Option<&str>,
    timeout: Option<Duration>,
) -> Result<Value> {
    let mut request = http.get(handshake_url(endpoint));
    if let Some(timeout) = timeout {
        request = request.timeout(timeout);
    }
    if let Some(token) = client_token.filter(|token| !token.trim().is_empty()) {
        request = request.header(CLIENT_TOKEN_HEADER, token);
    }
    if let Some(device_id) = client_device_id {
        request = request.header(CLIENT_DEVICE_ID_HEADER, device_id);
    }
    let response = request.send().map_err(graphql_transport_error)?;
    let not_volt = || {
        NativeCallError::new(
            NativeErrorKind::InvalidInput,
            format!("Not a VOLT server: {endpoint}"),
        )
        .with_code(Some(NOT_A_VOLT_SERVER_CODE.to_string()))
        .into_anyhow()
    };
    if !response.status().is_success() {
        return Err(not_volt());
    }
    let body = response.json::<Value>().map_err(|_| not_volt())?;
    let handshake = parse_handshake(&body).map_err(|_| not_volt())?;
    serde_json::to_value(handshake).context("failed to encode handshake")
}

fn normalize_host_input_value(payload: &Value) -> Result<Value> {
    let input = payload.get("input").and_then(Value::as_str).unwrap_or("");
    let candidates = normalize_host_input(input)
        .map_err(|error| native_error(NativeErrorKind::InvalidInput, error.to_string()))?;
    Ok(json!({ "candidates": candidates }))
}

/// Stateless roster operation: `{ roster, ...args }` in, updated roster out.
/// Persistence stays with the host app; the core owns the semantics.
fn roster_call(
    payload: &Value,
    apply: impl FnOnce(&mut AccountRoster, &Value) -> Result<()>,
) -> Result<Value> {
    let mut roster = AccountRoster::from_json(payload.get("roster").unwrap_or(&Value::Null));
    apply(&mut roster, payload)
        .map_err(|error| native_error(NativeErrorKind::InvalidInput, error.to_string()))?;
    Ok(json!({ "roster": roster.to_json() }))
}

fn roster_key(payload: &Value) -> Result<AccountKey> {
    Ok(AccountKey::new(
        required_string(payload, "serverId")?,
        required_string(payload, "userId")?,
    ))
}

fn graphql_error_code(errors: &[Value]) -> Option<String> {
    errors
        .iter()
        .filter_map(|error| error.get("extensions"))
        .filter_map(|extensions| extensions.get("code"))
        .filter_map(Value::as_str)
        .find(|code| !code.trim().is_empty())
        .map(ToString::to_string)
}

fn graphql_transport_error(error: reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
        native_error(
            NativeErrorKind::Timeout,
            format!(
                "GraphQL request timed out after {} seconds",
                NATIVE_REQUEST_TIMEOUT.as_secs()
            ),
        )
    } else if error.is_connect() {
        native_error(
            NativeErrorKind::Network,
            format!("Unable to connect to the VOLT server: {error}"),
        )
    } else {
        native_error(
            NativeErrorKind::Network,
            format!("GraphQL request failed: {error}"),
        )
    }
}

fn graphql_http_error(error: reqwest::Error) -> anyhow::Error {
    if let Some(status) = error.status() {
        let kind = if status == reqwest::StatusCode::UNAUTHORIZED
            || status == reqwest::StatusCode::FORBIDDEN
        {
            NativeErrorKind::Auth
        } else {
            NativeErrorKind::Http
        };
        NativeCallError::new(kind, format!("GraphQL request returned HTTP {status}"))
            .with_status_code(status.as_u16())
            .into_anyhow()
    } else {
        native_error(
            NativeErrorKind::Http,
            format!("GraphQL request returned an HTTP error: {error}"),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use volt_client_core::playback::native::absolute_url;

    use super::{
        NativeErrorKind, graphql_errors_error, native_error, native_error_payload, playback_stream,
        signed_out_auth_snapshot,
    };

    #[test]
    fn abi_version_matches_v1_native_contract() {
        assert_eq!(super::volt_native_abi_version(), 1);
    }

    #[test]
    fn c_callers_can_free_what_the_library_returned() {
        let endpoint = c"http://127.0.0.1:1";
        let runtime = super::volt_native_runtime_new(endpoint.as_ptr());
        assert!(!runtime.is_null());
        let response = super::volt_native_call(runtime, c"no such method".as_ptr(), std::ptr::null());
        assert!(!response.is_null());

        // SAFETY: both pointers come from the library and are freed once; null is allowed.
        unsafe {
            super::volt_native_string_free(response);
            super::volt_native_runtime_free(runtime);
            super::volt_native_string_free(std::ptr::null_mut());
            super::volt_native_runtime_free(std::ptr::null_mut());
        }
    }

    #[test]
    fn native_http_timeouts_are_bounded_for_ui_calls() {
        assert_eq!(super::NATIVE_CONNECT_TIMEOUT.as_secs(), 8);
        assert_eq!(super::NATIVE_REQUEST_TIMEOUT.as_secs(), 30);
    }

    #[test]
    fn native_error_payload_marks_timeouts_retryable() {
        let error = native_error(NativeErrorKind::Timeout, "request timed out");
        let payload = native_error_payload(&error);

        assert_eq!(payload["kind"], "timeout");
        assert_eq!(payload["retryable"], true);
        assert_eq!(payload["message"], "request timed out");
    }

    #[test]
    fn graphql_errors_with_auth_code_use_auth_kind() {
        let error = graphql_errors_error(&[json!({
            "message": "authenticated access token required",
            "extensions": { "code": "UNAUTHENTICATED" }
        })]);
        let payload = native_error_payload(&error);

        assert_eq!(payload["kind"], "auth");
        assert_eq!(payload["code"], "UNAUTHENTICATED");
        assert_eq!(payload["retryable"], false);
    }

    #[test]
    fn change_password_mutation_returns_refreshable_session_payload() {
        assert!(super::CHANGE_MY_PASSWORD_MUTATION.contains("changeMyPassword"));
        assert!(super::CHANGE_MY_PASSWORD_MUTATION.contains("refreshToken"));
        assert!(super::CHANGE_MY_PASSWORD_MUTATION.contains("accessTokenExpiresAtMs"));
    }

    #[test]
    fn bootstrap_owner_mutation_returns_refreshable_session_payload() {
        assert!(super::BOOTSTRAP_OWNER_MUTATION.contains("bootstrapOwner(input"));
        assert!(!super::BOOTSTRAP_OWNER_MUTATION.contains("bootstrapOwnerBrowser"));
        assert!(super::BOOTSTRAP_OWNER_MUTATION.contains("refreshToken"));
        // SessionAuthenticationPayload carries access under viewer only.
        let viewer_block = super::BOOTSTRAP_OWNER_MUTATION
            .split("session {")
            .next()
            .expect("viewer block");
        assert!(viewer_block.contains("access {"));
    }

    #[test]
    fn client_not_authorized_errors_are_auth_but_never_refreshed() {
        let error = graphql_errors_error(&[json!({
            "message": "client is not authorized",
            "extensions": { "code": "CLIENT_NOT_AUTHORIZED" }
        })]);
        let payload = native_error_payload(&error);

        assert_eq!(payload["kind"], "auth");
        assert_eq!(payload["code"], "CLIENT_NOT_AUTHORIZED");
        assert!(!super::is_refreshable_auth_error(&error));
    }

    #[test]
    fn normalizes_host_input_for_the_connect_screen() {
        let value = super::normalize_host_input_value(&json!({ "input": "volt.local" }))
            .expect("valid input");
        assert_eq!(
            value["candidates"],
            json!(["https://volt.local", "http://volt.local:7070"])
        );
        assert!(super::normalize_host_input_value(&json!({ "input": " " })).is_err());
    }

    #[test]
    fn roster_calls_round_trip_the_core_store() {
        let value = super::roster_call(
            &json!({
                "roster": null,
                "account": {
                    "serverId": "srv", "userId": "u1",
                    "username": "alex", "displayName": "Alex"
                },
                "nowMs": 5
            }),
            |roster, payload| {
                let account = serde_json::from_value(payload["account"].clone())?;
                roster.remember_account(account, 5);
                Ok(())
            },
        )
        .expect("roster call");
        assert_eq!(value["roster"]["accounts"][0]["signedIn"], true);
        assert_eq!(value["roster"]["activeAccount"]["userId"], "u1");
    }

    #[test]
    fn unauthenticated_errors_are_refreshable() {
        let error = graphql_errors_error(&[json!({
            "message": "access token expired",
            "extensions": { "code": "UNAUTHENTICATED" }
        })]);

        assert!(super::is_refreshable_auth_error(&error));
    }

    #[test]
    fn forbidden_errors_are_not_refreshable() {
        let error = graphql_errors_error(&[json!({
            "message": "access denied",
            "extensions": { "code": "FORBIDDEN" }
        })]);

        assert!(!super::is_refreshable_auth_error(&error));
    }

    #[test]
    fn ingest_event_invalidates_shared_runtime_scopes() {
        let runtime =
            super::VoltNativeRuntime::new("http://volt.local".to_string()).expect("runtime");

        let response = runtime
            .call(
                "ingestEvent",
                json!({
                    "id": "018f2d7a-7b14-7c2a-90f7-f7997b5f9241",
                    "topic": "playback.bookmark_updated",
                    "sequence": 7,
                    "occurredAtMs": 123,
                    "correlationId": null,
                    "payloadJson": "{}"
                }),
            )
            .expect("event should ingest");

        assert_eq!(
            response["invalidatedScopes"],
            json!(["playback", "personalization", "audit"])
        );
        assert_eq!(response["retainedEventCount"], 1);
    }

    #[test]
    fn absolute_url_keeps_full_urls() {
        assert_eq!(
            absolute_url("http://volt.local", "https://cdn.example/media.m3u8"),
            "https://cdn.example/media.m3u8"
        );
    }

    #[test]
    fn absolute_url_resolves_server_relative_urls() {
        assert_eq!(
            absolute_url("http://volt.local/", "/media/leases/123/file"),
            "http://volt.local/media/leases/123/file"
        );
    }

    #[test]
    fn playback_stream_prefers_direct_file_for_direct_sessions() {
        let stream = playback_stream(
            "http://volt.local",
            &json!({
                "delivery": {
                    "fileUrl": "/media/leases/file/file",
                    "variantManifestUrl": "/media/leases/hls/variant.m3u8"
                },
                "session": { "selectedMethod": "DIRECT_FILE" },
                "lease": { "requestedPositionMs": 42, "mediaTimeOriginMs": 0 }
            }),
        )
        .expect("stream should resolve");

        assert_eq!(stream["kind"], "direct_file");
        assert_eq!(stream["url"], "http://volt.local/media/leases/file/file");
        assert_eq!(stream["positionMs"], 42);
    }

    #[test]
    fn playback_stream_uses_hls_for_transcoded_sessions() {
        let stream = playback_stream(
            "http://volt.local",
            &json!({
                "delivery": {
                    "fileUrl": null,
                    "variantManifestUrl": "/media/leases/hls/variant.m3u8"
                },
                "session": { "selectedMethod": "HLS_TRANSCODE" },
                "lease": { "requestedPositionMs": 5000, "mediaTimeOriginMs": 5000 }
            }),
        )
        .expect("stream should resolve");

        assert_eq!(stream["kind"], "hls");
        assert_eq!(
            stream["url"],
            "http://volt.local/media/leases/hls/variant.m3u8"
        );
    }

    #[test]
    fn signed_out_auth_snapshot_is_explicit() {
        let snapshot = signed_out_auth_snapshot();

        assert_eq!(snapshot["isAuthenticated"], false);
        assert!(snapshot["viewer"].is_null());
        assert!(snapshot["access"]["global"].as_array().is_some());
    }
}

fn absolutize_artwork(value: &mut Value, endpoint: &str) {
    match value {
        Value::Array(items) => { for item in items { absolutize_artwork(item, endpoint); } }
        Value::Object(fields) => {
            for (name, value) in fields {
                if matches!(name.as_str(), "posterUrl" | "backdropUrl" | "imageUrl" | "logoUrl") {
                    if let Some(path) = value.as_str().filter(|path| path.starts_with("/artwork/")) {
                        *value = Value::String(format!("{}{path}", endpoint.trim_end_matches('/')));
                    }
                } else { absolutize_artwork(value, endpoint); }
            }
        }
        _ => {}
    }
}
