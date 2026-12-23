mod playback_quality;
mod track_preferences;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::str::FromStr;

use js_sys::{Function, Promise, Reflect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use serde_wasm_bindgen::from_value;
use volt_client_core::ClientConfig;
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
use volt_client_core::audit::graphql::LOAD_AUDIT_LOG_QUERY;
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
    LOAD_VIEWER_QUERY, SESSION_EVENT_HISTORY_QUERY,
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
    LOAD_LIBRARY_ROOTS_QUERY, LOAD_MOVIE_QUERY, LOAD_MOVIES_QUERY, LOAD_PLAYER_HOME_QUERY,
    LOAD_PLAYER_LIBRARIES_QUERY, LOAD_PLAYER_LIBRARY_QUERY,
    LOAD_PLAYER_LIBRARY_TITLES_QUERY, LOAD_PLAYER_SEARCH_QUERY,
    LOAD_WEB_PLAYER_LIBRARY_LEGACY_QUERY, LOAD_WEB_PLAYER_LIBRARY_QUERY,
    LOAD_PLAYER_SEASON_QUERY, LOAD_PLAYER_TITLE_QUERY, LOAD_SERIES_DETAIL_QUERY,
    LOAD_SERIES_LIST_QUERY, SCAN_LIBRARY_ROOT_MUTATION, UPDATE_EPISODE_METADATA_MUTATION,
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
    SET_USER_ITEM_PLAYED_MUTATION, SET_USER_ITEMS_PLAYED_MUTATION, SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION,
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
    PING_PLAYBACK_SESSION_MUTATION, PLAYABLE_VERSIONS_QUERY, SET_PLAYABLE_VERSION_MUTATION,
    PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY, PLAYBACK_DECISION_QUERY,
    PLAYBACK_EVENT_HISTORY_QUERY, PLAYBACK_SESSION_QUERY, REPORT_PLAYBACK_PROGRESS_MUTATION,
    SEEK_PLAYBACK_MUTATION, SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION,
    START_PLAYBACK_MUTATION,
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
    ADMIN_EVENTS_SUBSCRIPTION, CLIENT_INVALIDATION_HISTORY_QUERY,
    CLIENT_INVALIDATIONS_SUBSCRIPTION, ClientInvalidationHistoryBatch, ClientInvalidationSnapshot,
    EVENT_HISTORY_QUERY, EventEnvelopeSnapshot, EventHistoryBatch, event_history_variables,
};
use volt_client_core::accounts::store::{AccountKey, AccountRoster, SavedAccount};
use volt_client_core::connect::authorization::{
    CLIENT_AUTHORIZATION_STATUS_QUERY, CLIENT_NOT_AUTHORIZED_CODE, CREATE_ACCOUNT_BROWSER_MUTATION,
    ClientAuthorizationInput, ClientAuthorizationRequest, PollBackoff,
    REQUEST_CLIENT_AUTHORIZATION_MUTATION, SERVER_IDENTITY_QUERY,
};
use volt_client_core::connect::handshake::parse_handshake;
use volt_client_core::connect::host::normalize_host_input;
use volt_client_core::projection::state::ProjectionState;
use volt_client_core::runtime::{
    BrowserSessionState, InvalidationScope, RuntimeCore, RuntimeEventKind,
};
use volt_client_core::saved_lists::graphql::{
    saved_collection_query, saved_list_mutation, saved_lists_query, saved_playlist_query,
};
use volt_client_core::search::graphql::{LOAD_SEARCH_STATUS_QUERY, SEARCH_QUERY};
use volt_client_core::search::projection::{SearchQuerySnapshot, SearchStatusQuerySnapshot};
use volt_model::common::time::TimestampMs;
use volt_model::identity::access::{
    DeviceAction, GlobalEntitlement, LibraryAction, Role, SessionAction, ViewerAccess,
};
use volt_model::identity::policy::UserPolicy;
use volt_model::identity::session::{AuthenticationMethod, SessionSummary};
use volt_model::identity::user::{UserAccount, UserProfile};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

const STORAGE_SESSION_HINT_KEY: &str = "volt.browser.session_hint";
const STORAGE_ACCOUNT_ROSTER_KEY: &str = "volt.browser.accounts";
const STORAGE_PLAYBACK_RATE_KEY: &str = "volt.player.playback_rate";
const STORAGE_AUTOPLAY_NEXT_KEY: &str = "volt.player.autoplay_next";
const DEFAULT_PLAYBACK_RATE: f64 = 1.0;
const DEFAULT_AUTOPLAY_NEXT_ENABLED: bool = true;
const NEXT_UP_VISIBLE_WINDOW_MS: u64 = 20_000;
const NEXT_UP_COUNTDOWN_MS: u64 = 5_000;
const NEXT_UP_COUNTDOWN_TICK_MS: i32 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PlaybackAttachStrategy {
    NativeHls,
    HlsJs,
    DirectFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PlaybackControllerPhase {
    Idle,
    Starting,
    Playing,
    Paused,
    Seeking,
    Recovering,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaybackBufferedRangeSnapshot {
    start_ms: u64,
    end_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaybackControllerErrorSnapshot {
    message: String,
    recoverable: bool,
    code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaybackControllerSnapshot {
    playable: Option<Value>,
    decision: Option<Value>,
    playback: Option<Value>,
    attach_strategy: Option<PlaybackAttachStrategy>,
    phase: PlaybackControllerPhase,
    paused: bool,
    logical_position_ms: u64,
    logical_runtime_ms: Option<u64>,
    scrub_preview_position_ms: Option<u64>,
    pending_direct_seek_position_ms: Option<u64>,
    buffered_ranges: Vec<PlaybackBufferedRangeSnapshot>,
    playback_rate: f64,
    quality_preference: String,
    selected_audio_track_index: Option<u32>,
    selected_subtitle_track_index: Option<u32>,
    current_chapter_index: Option<u32>,
    error: Option<PlaybackControllerErrorSnapshot>,
    seek_alignment: Option<String>,
    playback_action_required: bool,
    chrome_visible: bool,
    chrome_pinned: bool,
    next_up_entry: Option<Value>,
    autoplay_next_enabled: bool,
    autoplay_next_canceled: bool,
    next_up_visible: bool,
    next_up_countdown_ms: Option<u64>,
    playback_generation: u64,
    media_mount_version: u64,
    desired_media_time_ms: Option<u64>,
    pending_client_offset_ms: Option<u64>,
}

impl Default for PlaybackControllerSnapshot {
    fn default() -> Self {
        Self {
            playable: None,
            decision: None,
            playback: None,
            attach_strategy: None,
            phase: PlaybackControllerPhase::Idle,
            paused: true,
            logical_position_ms: 0,
            logical_runtime_ms: None,
            scrub_preview_position_ms: None,
            pending_direct_seek_position_ms: None,
            buffered_ranges: Vec::new(),
            playback_rate: DEFAULT_PLAYBACK_RATE,
            quality_preference: "auto".to_string(),
            selected_audio_track_index: None,
            selected_subtitle_track_index: None,
            current_chapter_index: None,
            error: None,
            seek_alignment: None,
            playback_action_required: false,
            chrome_visible: true,
            chrome_pinned: false,
            next_up_entry: None,
            autoplay_next_enabled: DEFAULT_AUTOPLAY_NEXT_ENABLED,
            autoplay_next_canceled: false,
            next_up_visible: false,
            next_up_countdown_ms: None,
            playback_generation: 0,
            media_mount_version: 0,
            desired_media_time_ms: None,
            pending_client_offset_ms: None,
        }
    }
}

#[derive(Debug, Default)]
struct PlaybackControllerState {
    snapshot: PlaybackControllerSnapshot,
    /// What a playlist plays after one title. It replaces the show's own next episode,
    /// and `None` inside means the playlist ends there.
    queued_next: Option<(String, Option<Value>)>,
    next_up_post_end: bool,
    next_up_countdown_deadline_ms: Option<u64>,
}

impl PlaybackControllerState {
    fn next_up_entry_for(&self, playable: &Value) -> Option<Value> {
        match &self.queued_next {
            Some((after, entry)) if json_string_at(playable, "/playableRef").as_ref() == Some(after) => {
                entry.clone()
            }
            _ => playable_next_up_entry(playable),
        }
    }

    fn refresh_next_up_entry(&mut self) {
        self.snapshot.next_up_entry = self
            .snapshot
            .playable
            .as_ref()
            .and_then(|playable| self.next_up_entry_for(playable));
    }

    fn advance_playback_generation(&mut self) {
        self.snapshot.playback_generation = self.snapshot.playback_generation.saturating_add(1);
    }

    fn advance_media_mount_version(&mut self) {
        self.snapshot.media_mount_version = self.snapshot.media_mount_version.saturating_add(1);
    }

    fn advance_playback_mount_cycle(&mut self) {
        self.advance_playback_generation();
        self.advance_media_mount_version();
    }
}

#[wasm_bindgen]
pub struct VoltRuntime {
    runtime: Rc<RefCell<RuntimeCore>>,
    projection: Rc<RefCell<ProjectionState>>,
    transport: JsValue,
    storage: JsValue,
    browser: JsValue,
    listeners: Rc<RefCell<BTreeMap<u32, Function>>>,
    playback_controller: Rc<RefCell<PlaybackControllerState>>,
    autoplay_next_interval_handle: Rc<Cell<Option<i32>>>,
    next_listener_id: Cell<u32>,
    subscription_callback: RefCell<Option<Closure<dyn FnMut(JsValue)>>>,
    subscription_disposer: RefCell<Option<Function>>,
    autoplay_next_interval_callback: RefCell<Option<Closure<dyn FnMut()>>>,
    /// Client token for non-browser hosts. Same-origin browsers leave this
    /// empty and rely on the server's HttpOnly `volt_client` cookie.
    client_token: RefCell<Option<String>>,
    authorization_poll: RefCell<PollBackoff>,
}

fn warn_js_listener_error(error: &JsValue) {
    let global = js_sys::global();
    let Ok(console) = Reflect::get(&global, &JsValue::from_str("console")) else {
        return;
    };
    let Ok(warn) = Reflect::get(&console, &JsValue::from_str("warn")) else {
        return;
    };
    let Ok(warn_fn) = warn.dyn_into::<Function>() else {
        return;
    };
    let _ = warn_fn.call2(
        &console,
        &JsValue::from_str("VoltRuntime listener callback failed"),
        error,
    );
}

fn notify_listeners(listeners: &RefCell<BTreeMap<u32, Function>>, value: &JsValue) {
    let callbacks: Vec<Function> = listeners.borrow().values().cloned().collect();
    for listener in callbacks {
        if let Err(error) = listener.call1(&JsValue::NULL, value) {
            warn_js_listener_error(&error);
        }
    }
}

fn emit_playback_controller_event(
    runtime: &Rc<RefCell<RuntimeCore>>,
    listeners: &RefCell<BTreeMap<u32, Function>>,
    playback_controller: &Rc<RefCell<PlaybackControllerState>>,
) {
    let payload = json!({
        "kind": RuntimeEventKind::PlaybackControllerChanged,
        "authSnapshot": runtime.borrow().auth_snapshot(),
        "connectionSnapshot": runtime.borrow().connection_snapshot(),
        "playerShellSnapshot": runtime.borrow().player_shell_snapshot(),
        "playbackControllerSnapshot": playback_controller.borrow().snapshot,
    });
    if let Ok(value) = to_value(&payload) {
        notify_listeners(listeners, &value);
    }
}

fn autoplay_next_deadline_remaining_ms(deadline_ms: u64) -> u64 {
    deadline_ms.saturating_sub(js_sys::Date::now().max(0.0) as u64)
}

fn clear_interval_handle(handle: &Cell<Option<i32>>) {
    let Some(interval_id) = handle.replace(None) else {
        return;
    };
    let global = js_sys::global();
    let Ok(clear_interval) = Reflect::get(&global, &JsValue::from_str("clearInterval")) else {
        return;
    };
    let Ok(clear_interval_fn) = clear_interval.dyn_into::<Function>() else {
        return;
    };
    let _ = clear_interval_fn.call1(&JsValue::NULL, &JsValue::from_f64(interval_id as f64));
}

#[wasm_bindgen]
impl VoltRuntime {
    #[wasm_bindgen(constructor)]
    pub fn new(endpoint: String, transport: JsValue, storage: JsValue, browser: JsValue) -> Self {
        Self {
            runtime: Rc::new(RefCell::new(RuntimeCore::new(ClientConfig { endpoint }))),
            projection: Rc::new(RefCell::new(ProjectionState::new())),
            transport,
            storage,
            browser,
            listeners: Rc::new(RefCell::new(BTreeMap::new())),
            playback_controller: Rc::new(RefCell::new(PlaybackControllerState::default())),
            autoplay_next_interval_handle: Rc::new(Cell::new(None)),
            next_listener_id: Cell::new(1),
            subscription_callback: RefCell::new(None),
            subscription_disposer: RefCell::new(None),
            autoplay_next_interval_callback: RefCell::new(None),
            client_token: RefCell::new(None),
            authorization_poll: RefCell::new(PollBackoff::new()),
        }
    }

    #[wasm_bindgen(js_name = subscribe)]
    pub fn subscribe(&self, listener: Function) -> u32 {
        let id = self.next_listener_id.get();
        self.next_listener_id.set(id.saturating_add(1));
        self.listeners.borrow_mut().insert(id, listener);
        id
    }

    #[wasm_bindgen(js_name = unsubscribe)]
    pub fn unsubscribe(&self, listener_id: u32) {
        self.listeners.borrow_mut().remove(&listener_id);
    }

    #[wasm_bindgen(js_name = authSnapshot)]
    pub fn auth_snapshot(&self) -> Result<JsValue, JsValue> {
        to_js_value(&self.runtime.borrow().auth_snapshot())
    }

    #[wasm_bindgen(js_name = connectionSnapshot)]
    pub fn connection_snapshot(&self) -> Result<JsValue, JsValue> {
        to_js_value(&self.runtime.borrow().connection_snapshot())
    }

    #[wasm_bindgen(js_name = playerShellSnapshot)]
    pub fn player_shell_snapshot(&self) -> Result<JsValue, JsValue> {
        to_js_value(&self.runtime.borrow().player_shell_snapshot())
    }

    #[wasm_bindgen(js_name = playbackControllerSnapshot)]
    pub fn playback_controller_snapshot(&self) -> Result<JsValue, JsValue> {
        to_js_value(&self.playback_controller.borrow().snapshot)
    }

    #[wasm_bindgen(js_name = subscriptionsUrl)]
    pub fn subscriptions_url(&self) -> String {
        self.runtime.borrow().subscriptions_url()
    }

    #[wasm_bindgen(js_name = maybeRestoreBrowserSession)]
    pub async fn maybe_restore_browser_session(&mut self) -> Result<bool, JsValue> {
        if storage_get(&self.storage, STORAGE_SESSION_HINT_KEY)
            .await?
            .is_none()
        {
            self.runtime.borrow_mut().clear_auth();
            self.reset_playback_controller();
            self.emit(RuntimeEventKind::AuthChanged);
            self.emit(RuntimeEventKind::ConnectionStateChanged);
            self.emit(RuntimeEventKind::PlayerShellChanged);
            return Ok(false);
        }

        self.runtime.borrow_mut().mark_restoring();
        self.emit(RuntimeEventKind::ConnectionStateChanged);

        match self.refresh_browser_session(None, None).await {
            Ok(_) => Ok(true),
            Err(_) => Ok(false),
        }
    }

    #[wasm_bindgen(js_name = loadOwnerBootstrapStatus)]
    pub async fn load_owner_bootstrap_status(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                query LoadOwnerBootstrapStatus {
                  ownerBootstrapStatus {
                    allowed
                  }
                }
                "#,
                json!({}),
                None,
            )
            .await?;
        to_js_value(&data)
    }

    /// Ordered base URLs to probe for free-form server input.
    #[wasm_bindgen(js_name = normalizeHostInput)]
    pub fn normalize_host_input(&self, input: String) -> Result<JsValue, JsValue> {
        let candidates = normalize_host_input(&input).map_err(js_error_from)?;
        to_js_value(&candidates)
    }

    /// `GET /api/volt/handshake` through the transport adapter.
    /// With `clientDeviceId`, an unapproved browser learns its own
    /// pending/denied state instead of a bare `required`.
    #[wasm_bindgen(js_name = handshake)]
    pub async fn handshake(&mut self, client_device_id: Option<String>) -> Result<JsValue, JsValue> {
        let client_token = self.client_token.borrow().clone();
        let body = call_js_async_method(
            &self.transport,
            "handshake",
            &to_js_value(&json!({
                "clientToken": client_token,
                "clientDeviceId": client_device_id,
            }))?,
        )
        .await?;
        let body = js_to_json(body)?;
        let handshake = parse_handshake(&body).map_err(|error| {
            js_coded_error(error.to_string(), "NOT_A_VOLT_SERVER")
        })?;
        to_js_value(&handshake)
    }

    #[wasm_bindgen(js_name = setClientToken)]
    pub fn set_client_token(&self, client_token: Option<String>) {
        *self.client_token.borrow_mut() = client_token.filter(|token| !token.trim().is_empty());
    }

    #[wasm_bindgen(js_name = requestClientAuthorization)]
    pub async fn request_client_authorization(
        &mut self,
        device: JsValue,
    ) -> Result<JsValue, JsValue> {
        let device: DeviceRegistrationDto = from_value(device)?;
        let input = ClientAuthorizationInput {
            client_device_id: device.client_device_id,
            name: device.name,
            platform: device.platform,
        };
        let data = self
            .graphql(REQUEST_CLIENT_AUTHORIZATION_MUTATION, input.variables(), None)
            .await?;
        self.authorization_poll.borrow_mut().reset();
        self.adopt_client_authorization(&data)
    }

    #[wasm_bindgen(js_name = clientAuthorizationStatus)]
    pub async fn client_authorization_status(
        &mut self,
        client_device_id: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                CLIENT_AUTHORIZATION_STATUS_QUERY,
                json!({ "clientDeviceId": client_device_id }),
                None,
            )
            .await?;
        self.adopt_client_authorization(&data)
    }

    #[wasm_bindgen(js_name = loadServerIdentity)]
    pub async fn load_server_identity(&mut self) -> Result<JsValue, JsValue> {
        let data = self.graphql(SERVER_IDENTITY_QUERY, json!({}), None).await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = createAccountBrowser)]
    pub async fn create_account_browser(
        &mut self,
        username: String,
        display_name: String,
        password: String,
        device: JsValue,
    ) -> Result<JsValue, JsValue> {
        let device: DeviceRegistrationDto = from_value(device)?;
        let variables = json!({
            "input": {
                "username": username,
                "displayName": display_name,
                "password": password,
                "device": {
                    "clientDeviceId": device.client_device_id,
                    "name": device.name,
                    "platform": device.platform,
                },
            }
        });
        let data = self
            .graphql(CREATE_ACCOUNT_BROWSER_MUTATION, variables, None)
            .await?;
        let payload: BrowserSessionPayloadDto = serde_json::from_value(
            data.get("createAccountBrowser")
                .cloned()
                .ok_or_else(|| js_error("missing createAccountBrowser payload"))?,
        )
        .map_err(js_error_from)?;
        self.apply_browser_session(payload.try_into()?);
        storage_set(&self.storage, STORAGE_SESSION_HINT_KEY, "1").await?;
        self.start_admin_events_if_allowed().await?;
        self.auth_snapshot()
    }

    /// Accounts saved on this browser for a server, most recently used first.
    #[wasm_bindgen(js_name = savedAccounts)]
    pub async fn saved_accounts(&self, server_id: String) -> Result<JsValue, JsValue> {
        let roster = self.load_roster().await?;
        to_js_value(&roster.accounts_for_server(&server_id))
    }

    #[wasm_bindgen(js_name = rememberAccount)]
    pub async fn remember_account(&self, account: JsValue) -> Result<JsValue, JsValue> {
        let account: SavedAccount = from_value(account)?;
        let mut roster = self.load_roster().await?;
        roster.remember_account(account, js_sys::Date::now().max(0.0) as u64);
        self.save_roster(&roster).await?;
        Ok(JsValue::TRUE)
    }

    #[wasm_bindgen(js_name = signOutSavedAccount)]
    pub async fn sign_out_saved_account(
        &self,
        server_id: String,
        user_id: String,
    ) -> Result<bool, JsValue> {
        let mut roster = self.load_roster().await?;
        let changed = roster.sign_out(&AccountKey::new(server_id, user_id));
        self.save_roster(&roster).await?;
        Ok(changed)
    }

    #[wasm_bindgen(js_name = removeSavedAccount)]
    pub async fn remove_saved_account(
        &self,
        server_id: String,
        user_id: String,
    ) -> Result<bool, JsValue> {
        let mut roster = self.load_roster().await?;
        let removed = roster
            .remove_account(&AccountKey::new(server_id, user_id))
            .is_some();
        self.save_roster(&roster).await?;
        Ok(removed)
    }

    #[wasm_bindgen(js_name = bootstrapOwnerBrowser)]
    pub async fn bootstrap_owner_browser(
        &mut self,
        username: String,
        display_name: String,
        password: String,
        device: JsValue,
    ) -> Result<JsValue, JsValue> {
        let device: DeviceRegistrationDto = from_value(device)?;
        let variables = json!({
            "input": {
                "username": username,
                "displayName": display_name,
                "password": password,
                "device": {
                    "clientDeviceId": device.client_device_id,
                    "name": device.name,
                    "platform": device.platform,
                },
            }
        });

        let data = self
            .graphql(
                r#"
                mutation BootstrapOwnerBrowser($input: BootstrapOwnerInput!) {
                  bootstrapOwnerBrowser(input: $input) {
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
                    session {
                      id
                      userId
                      deviceId
                      authentication
                      lastSeenAtMs
                      revoked
                    }
                    accessToken
                    accessTokenExpiresAtMs
                  }
                }
                "#,
                variables,
                None,
            )
            .await?;

        let payload: BrowserSessionPayloadDto = serde_json::from_value(
            data.get("bootstrapOwnerBrowser")
                .cloned()
                .ok_or_else(|| js_error("missing bootstrapOwnerBrowser payload"))?,
        )
        .map_err(js_error_from)?;
        self.apply_browser_session(payload.try_into()?);
        storage_set(&self.storage, STORAGE_SESSION_HINT_KEY, "1").await?;
        self.start_admin_events_if_allowed().await?;
        self.auth_snapshot()
    }

    #[wasm_bindgen(js_name = signInBrowser)]
    pub async fn sign_in_browser(
        &mut self,
        username: String,
        password: String,
        device: JsValue,
        pin: Option<String>,
        two_factor_code: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let device: DeviceRegistrationDto = from_value(device)?;
        let mut variables = json!({
            "input": {
                "username": username,
                "password": password,
                "pin": pin,
                "device": {
                    "clientDeviceId": device.client_device_id,
                    "name": device.name,
                    "platform": device.platform,
                },
            }
        });

        if let Some(code)=two_factor_code { variables["input"]["twoFactorCode"]=json!(code); }
        let data = self
            .graphql(
                r#"
                mutation SignInBrowser($input: SignInInput!) {
                  signInBrowser(input: $input) {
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
                    session {
                      id
                      userId
                      deviceId
                      authentication
                      lastSeenAtMs
                      revoked
                    }
                    accessToken
                    accessTokenExpiresAtMs
                  }
                }
                "#,
                variables,
                None,
            )
            .await?;

        let payload: BrowserSessionPayloadDto = serde_json::from_value(
            data.get("signInBrowser")
                .cloned()
                .ok_or_else(|| js_error("missing signInBrowser payload"))?,
        )
        .map_err(js_error_from)?;
        self.apply_browser_session(payload.try_into()?);
        storage_set(&self.storage, STORAGE_SESSION_HINT_KEY, "1").await?;
        self.start_admin_events_if_allowed().await?;
        let result = self.auth_snapshot()?;
        Ok(result)
    }

    /// Refresh the browser session. With `userId`, the server uses that
    /// account's `volt_refresh_token.<userId>` cookie so several accounts can
    /// stay signed in side by side.
    #[wasm_bindgen(js_name = refreshBrowserSession)]
    pub async fn refresh_browser_session(
        &mut self,
        user_id: Option<String>,
        pin: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation RefreshBrowserSession($userId: String, $pin: String) {
                  refreshBrowserSession(userId: $userId, pin: $pin) {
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
                    session {
                      id
                      userId
                      deviceId
                      authentication
                      lastSeenAtMs
                      revoked
                    }
                    accessToken
                    accessTokenExpiresAtMs
                  }
                }
                "#,
                json!({"userId": user_id, "pin": pin}),
                None,
            )
            .await;

        match data {
            Ok(data) => {
                let payload: BrowserSessionPayloadDto = serde_json::from_value(
                    data.get("refreshBrowserSession")
                        .cloned()
                        .ok_or_else(|| js_error("missing refreshBrowserSession payload"))?,
                )
                .map_err(js_error_from)?;
                self.apply_browser_session(payload.try_into()?);
                storage_set(&self.storage, STORAGE_SESSION_HINT_KEY, "1").await?;
                self.start_admin_events_if_allowed().await?;
                self.auth_snapshot()
            }
            Err(error) => {
                self.stop_admin_events()?;
                storage_remove(&self.storage, STORAGE_SESSION_HINT_KEY).await?;
                self.runtime.borrow_mut().clear_auth();
                self.reset_playback_controller();
                self.runtime.borrow_mut().mark_error(js_string(&error));
                self.emit(RuntimeEventKind::AuthChanged);
                self.emit(RuntimeEventKind::ConnectionStateChanged);
                self.emit(RuntimeEventKind::PlayerShellChanged);
                Err(error)
            }
        }
    }

    #[wasm_bindgen(js_name = loadLiveTv)]
    pub async fn load_live_tv(&self, guide: bool, refresh: Option<bool>) -> Result<JsValue, JsValue> {
        let data = self.graphql("query($guide:Boolean!,$refresh:Boolean!){liveTv:liveTvStatus(guide:$guide,refresh:$refresh){enabled dvrSupported serverTime provider{name url} kodiSources{id name} channels{id name number group sourceName programs{title description category isNew startsAt endsAt}}}}", json!({"guide":guide,"refresh":refresh.unwrap_or(false)}), Some(self.current_access_token()?)).await?;
        to_value(&data).map_err(js_error_from)
    }
    #[wasm_bindgen(js_name = kodiMenu)]
    pub async fn kodi_menu(&self, source_id: String, folder: String) -> Result<JsValue, JsValue> {
        let data = self.graphql("query($sourceId:String!,$folder:String!){kodiMenu:kodiMenuEntries(sourceId:$sourceId,folder:$folder){id name folder group groupId}}", json!({"sourceId":source_id,"folder":folder}), Some(self.current_access_token()?)).await?;
        to_value(&data).map_err(js_error_from)
    }
    #[wasm_bindgen(js_name = startLiveTv)]
    pub async fn start_live_tv(&self, channel_id: String) -> Result<JsValue, JsValue> {
        let data = self.graphql("mutation($id:String!){startLiveTv:startLiveTvSession(channelId:$id){id streamUrl channelName}}", json!({"id":channel_id}), Some(self.current_access_token()?)).await?;
        to_value(&data).map_err(js_error_from)
    }
    #[wasm_bindgen(js_name = stopLiveTv)]
    pub async fn stop_live_tv(&self, session_id: String) -> Result<JsValue, JsValue> {
        let data = self.graphql("mutation($id:String!){stopLiveTv(sessionId:$id)}", json!({"id":session_id}), Some(self.current_access_token()?)).await?;
        to_value(&data).map_err(js_error_from)
    }

    /// The files of a movie or episode, marked with the one this device would play at
    /// the given quality.
    #[wasm_bindgen(js_name = loadPlayableVersions)]
    pub async fn load_playable_versions(&self, playable_ref: String, quality: String) -> Result<JsValue, JsValue> {
        let profile = js_to_json(self.start_playback_profile_probe()?.await?)?;
        let profile = playback_quality::profile_for_quality(profile, &quality).map_err(js_error)?;
        let data = self.graphql(PLAYABLE_VERSIONS_QUERY, json!({"playableRef":playable_ref,"playbackProfile":profile}), Some(self.current_access_token()?)).await?;
        to_value(&data).map_err(js_error_from)
    }

    /// Remembers the version to play, or goes back to the best one without an id.
    #[wasm_bindgen(js_name = setPlayableVersion)]
    pub async fn set_playable_version(&self, playable_ref: String, media_source_id: Option<String>) -> Result<JsValue, JsValue> {
        let data = self.graphql(SET_PLAYABLE_VERSION_MUTATION, json!({"playableRef":playable_ref,"mediaSourceId":media_source_id}), Some(self.current_access_token()?)).await?;
        to_value(&data).map_err(js_error_from)
    }

    /// The cast and crew of a movie or a show.
    #[wasm_bindgen(js_name = loadTitleCredits)]
    pub async fn load_title_credits(&self, item_id: String) -> Result<JsValue, JsValue> {
        let data = self.graphql("query TitleCredits($itemId: String!) { titleCredits(itemId: $itemId) { person { id name photoUrl } kind character job position } }", json!({"itemId":item_id}), Some(self.current_access_token()?)).await?;
        to_value(&data).map_err(js_error_from)
    }

    /// One person and the titles of theirs that this viewer can see.
    #[wasm_bindgen(js_name = loadPerson)]
    pub async fn load_person(&self, id: String) -> Result<JsValue, JsValue> {
        let data = self.graphql("query Person($id: String!) { person(id: $id) { id name biography photoUrl birthday deathday birthplace titles { itemKind itemId title year posterUrl character job librarySlug titleSlug } } }", json!({"id":id}), Some(self.current_access_token()?)).await?;
        to_value(&data).map_err(js_error_from)
    }

    /// Cast and crew by name, from titles this viewer can see.
    #[wasm_bindgen(js_name = searchPeople)]
    pub async fn search_people(&self, query: String, limit: Option<u32>) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                "query SearchPeople($query: String!, $limit: Int) { searchPeople(query: $query, limit: $limit) { id name photoUrl titleCount } }",
                json!({ "query": query, "limit": limit }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_value(&data).map_err(js_error_from)
    }

    #[wasm_bindgen(js_name = prepareTrailer)]
    pub async fn prepare_trailer(&self, item_ref: String) -> Result<JsValue, JsValue> {
        let access_token = self.current_access_token()?;
        let data = self.graphql("mutation PrepareTrailer($itemRef: String!) { prepareTrailer(itemRef:$itemRef) { state message streamUrl provider } }", json!({"itemRef":item_ref}), Some(access_token)).await?;
        to_value(&data).map_err(js_error_from)
    }

    #[wasm_bindgen(js_name = lockProfile)]
    pub async fn lock_profile(&mut self) -> Result<bool, JsValue> {
        let access_token=self.current_access_token()?;
        self.graphql("mutation { lockProfile }",json!({}),Some(access_token)).await?;
        self.stop_admin_events()?;
        self.runtime.borrow_mut().clear_auth();
        self.reset_playback_controller();
        self.emit(RuntimeEventKind::AuthChanged);
        self.emit(RuntimeEventKind::PlayerShellChanged);
        Ok(true)
    }

    #[wasm_bindgen(js_name = signOutBrowser)]
    pub async fn sign_out_browser(&mut self, session_id: Option<String>) -> Result<bool, JsValue> {
        let variables = json!({ "sessionId": session_id });
        let access_token = self.current_access_token()?;
        let data = self
            .graphql(
                r#"
                mutation SignOutBrowser($sessionId: String) {
                  signOutBrowser(sessionId: $sessionId)
                }
                "#,
                variables,
                Some(access_token),
            )
            .await?;
        self.stop_admin_events()?;
        storage_remove(&self.storage, STORAGE_SESSION_HINT_KEY).await?;
        self.runtime.borrow_mut().clear_auth();
        self.reset_playback_controller();
        self.emit(RuntimeEventKind::AuthChanged);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        self.emit(RuntimeEventKind::PlayerShellChanged);
        Ok(data
            .get("signOutBrowser")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    #[wasm_bindgen(js_name = loadViewer)]
    pub async fn load_viewer(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_VIEWER_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        ViewerQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Identity);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Sessions);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadAuthProviders)]
    pub async fn load_auth_providers(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                query LoadAuthProviders {
                  authProviders
                }
                "#,
                json!({}),
                None,
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadUsers)]
    pub async fn load_users(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                query LoadUsers {
                  users {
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
                  }
                }
                "#,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Identity);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadUser)]
    pub async fn load_user(&mut self, user_id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                query LoadUser($id: String!) {
                  user(id: $id) {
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
                  }
                }
                "#,
                json!({ "id": user_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Identity);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadCurrentSession)]
    pub async fn load_current_session(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_CURRENT_SESSION_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        CurrentSessionSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Sessions);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSessions)]
    pub async fn load_sessions(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_SESSIONS_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        SessionListSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Sessions);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadJobs)]
    pub async fn load_jobs(
        &mut self,
        filter: Option<JsValue>,
        page: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let variables = json!({
            "filter": filter.map(js_to_json).transpose()?.unwrap_or(Value::Null),
            "page": page.map(js_to_json).transpose()?.unwrap_or(Value::Null),
        });
        let data = self
            .graphql(
                LOAD_JOBS_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        JobsSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Jobs);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadJobRuns)]
    pub async fn load_job_runs(
        &mut self,
        filter: Option<JsValue>,
        page: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let variables = json!({
            "filter": filter.map(js_to_json).transpose()?.unwrap_or(Value::Null),
            "page": page.map(js_to_json).transpose()?.unwrap_or(Value::Null),
        });
        let data = self
            .graphql(
                LOAD_JOB_RUNS_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        JobRunsSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Jobs);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadJobRun)]
    pub async fn load_job_run(&mut self, id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_JOB_RUN_QUERY,
                json!({ "id": id }),
                Some(self.current_access_token()?),
            )
            .await?;
        JobRunQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Jobs);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = runJobNow)]
    pub async fn run_job_now(&mut self, id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                RUN_JOB_NOW_MUTATION,
                json!({ "id": id }),
                Some(self.current_access_token()?),
            )
            .await?;
        RunJobNowSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Jobs);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadCollection)]
    pub async fn load_collection(&mut self, id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                COLLECTION_QUERY,
                json!({ "id": id }),
                Some(self.current_access_token()?),
            )
            .await?;
        CollectionQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Collections);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadCollections)]
    pub async fn load_collections(
        &mut self,
        owner_user_id: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                COLLECTIONS_QUERY,
                json!({ "ownerUserId": owner_user_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        CollectionsQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Collections);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadCollectionsContainingItem)]
    pub async fn load_collections_containing_item(
        &mut self,
        item_id: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                COLLECTIONS_CONTAINING_ITEM_QUERY,
                json!({ "itemId": item_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        CollectionsContainingItemQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Collections);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    /// The collections and playlists of this account, with a few posters each.
    #[wasm_bindgen(js_name = loadSavedLists)]
    pub async fn load_saved_lists(&self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                &saved_lists_query(),
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    /// One list with all of its titles. `kind` is `collection` or `playlist`.
    #[wasm_bindgen(js_name = loadSavedList)]
    pub async fn load_saved_list(&self, kind: String, id: String) -> Result<JsValue, JsValue> {
        let query = if kind == "playlist" {
            saved_playlist_query()
        } else {
            saved_collection_query()
        };
        let data = self
            .graphql(
                &query,
                json!({ "id": id }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    /// Creates, renames, fills, reorders or deletes a list; `operation` names the mutation.
    #[wasm_bindgen(js_name = changeSavedList)]
    pub async fn change_saved_list(
        &mut self,
        operation: String,
        input: JsValue,
    ) -> Result<JsValue, JsValue> {
        let document = saved_list_mutation(&operation)
            .ok_or_else(|| JsValue::from_str("unknown change to a saved list"))?;
        let data = self
            .graphql(
                document,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        for scope in [
            InvalidationScope::Collections,
            InvalidationScope::Playlists,
            InvalidationScope::Audit,
        ] {
            self.runtime.borrow_mut().invalidate(scope);
        }
        self.emit(RuntimeEventKind::DataInvalidated);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = createCollection)]
    pub async fn create_collection(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                CREATE_COLLECTION_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        CreateCollectionSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Collections);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = addCollectionItems)]
    pub async fn add_collection_items(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                ADD_COLLECTION_ITEMS_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        AddCollectionItemsSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Collections);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = removeCollectionItems)]
    pub async fn remove_collection_items(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                REMOVE_COLLECTION_ITEMS_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        RemoveCollectionItemsSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Collections);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlaylist)]
    pub async fn load_playlist(&mut self, id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PLAYLIST_QUERY,
                json!({ "id": id }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaylistQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Playlists);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlaylists)]
    pub async fn load_playlists(
        &mut self,
        owner_user_id: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PLAYLISTS_QUERY,
                json!({ "ownerUserId": owner_user_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaylistsQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Playlists);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = createPlaylist)]
    pub async fn create_playlist(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                CREATE_PLAYLIST_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        CreatePlaylistSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Playlists);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = updatePlaylist)]
    pub async fn update_playlist(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                UPDATE_PLAYLIST_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        UpdatePlaylistSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Playlists);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = addPlaylistItems)]
    pub async fn add_playlist_items(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                ADD_PLAYLIST_ITEMS_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        AddPlaylistItemsSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Playlists);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = movePlaylistItem)]
    pub async fn move_playlist_item(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                MOVE_PLAYLIST_ITEM_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        MovePlaylistItemSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Playlists);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = removePlaylistItems)]
    pub async fn remove_playlist_items(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                REMOVE_PLAYLIST_ITEMS_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        RemovePlaylistItemsSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Playlists);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = updatePlaylistShare)]
    pub async fn update_playlist_share(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                UPDATE_PLAYLIST_SHARE_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        UpdatePlaylistShareSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Playlists);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = removePlaylistShare)]
    pub async fn remove_playlist_share(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                REMOVE_PLAYLIST_SHARE_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        RemovePlaylistShareSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Playlists);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadCurrentDevice)]
    pub async fn load_current_device(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_CURRENT_DEVICE_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        CurrentDeviceSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Devices);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Sessions);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadDevices)]
    pub async fn load_devices(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_DEVICES_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        DeviceListSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Devices);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Sessions);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadEventHistory)]
    pub async fn load_event_history(
        &mut self,
        options: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let options = options.map(js_to_json).transpose()?.unwrap_or(Value::Null);
        let after_sequence = match options.get("afterSequence") {
            Some(Value::Null) | None => self.projection.borrow().latest_sequence().unwrap_or(0),
            Some(value) => value
                .as_u64()
                .ok_or_else(|| js_error("afterSequence must be an integer"))?,
        };
        let response = self
            .load_event_history_after(
                after_sequence,
                options.get("limit").cloned().unwrap_or(Value::Null),
            )
            .await?;
        to_js_value(&response)
    }

    async fn load_event_history_after(
        &mut self,
        after_sequence: u64,
        limit: Value,
    ) -> Result<Value, JsValue> {
        let data = self
            .graphql(
                EVENT_HISTORY_QUERY,
                event_history_variables(after_sequence, limit),
                Some(self.current_access_token()?),
            )
            .await?;
        let (event_history, events) = EventHistoryBatch::from_graphql_data(&data)
            .map_err(js_error_from)?
            .into_parts();

        let (invalidated_scopes, retained_event_count, latest_sequence, connection_snapshot) = {
            let mut projection = self.projection.borrow_mut();
            let mut runtime = self.runtime.borrow_mut();
            let invalidated_scopes = projection.apply_all_to_runtime(events, &mut runtime);
            (
                invalidated_scopes,
                projection.len(),
                projection.latest_sequence(),
                runtime.connection_snapshot(),
            )
        };
        let has_invalidations = !invalidated_scopes.is_empty();
        if has_invalidations {
            self.emit(RuntimeEventKind::DataInvalidated);
        }

        Ok(json!({
            "eventHistory": event_history,
            "afterSequence": after_sequence,
            "latestSequence": latest_sequence,
            "invalidatedScopes": invalidated_scopes,
            "retainedEventCount": retained_event_count,
            "connectionSnapshot": connection_snapshot,
        }))
    }

    async fn load_client_invalidation_history_after(
        &mut self,
        after_sequence: u64,
        limit: Value,
    ) -> Result<Value, JsValue> {
        let data = self
            .graphql(
                CLIENT_INVALIDATION_HISTORY_QUERY,
                event_history_variables(after_sequence, limit),
                Some(self.current_access_token()?),
            )
            .await?;
        let (client_invalidation_history, invalidations) =
            ClientInvalidationHistoryBatch::from_graphql_data(&data)
                .map_err(js_error_from)?
                .into_parts();

        let (invalidated_scopes, retained_event_count, latest_sequence, connection_snapshot) = {
            let mut projection = self.projection.borrow_mut();
            let mut runtime = self.runtime.borrow_mut();
            let invalidated_scopes =
                projection.apply_client_invalidations_to_runtime(invalidations, &mut runtime);
            (
                invalidated_scopes,
                projection.len(),
                projection.latest_sequence(),
                runtime.connection_snapshot(),
            )
        };
        if !invalidated_scopes.is_empty() {
            self.emit(RuntimeEventKind::DataInvalidated);
        }

        Ok(json!({
            "clientInvalidationHistory": client_invalidation_history,
            "afterSequence": after_sequence,
            "latestSequence": latest_sequence,
            "invalidatedScopes": invalidated_scopes,
            "retainedEventCount": retained_event_count,
            "connectionSnapshot": connection_snapshot,
        }))
    }

    #[wasm_bindgen(js_name = renameCurrentDevice)]
    pub async fn rename_current_device(&mut self, name: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                RENAME_CURRENT_DEVICE_MUTATION,
                json!({ "name": name }),
                Some(self.current_access_token()?),
            )
            .await?;
        DeviceSnapshot::from_rename_current_device_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Devices);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setDeviceCustomName)]
    pub async fn set_device_custom_name(
        &mut self,
        device_id: String,
        custom_name: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_DEVICE_CUSTOM_NAME_MUTATION,
                json!({
                    "input": {
                        "deviceId": device_id,
                        "customName": custom_name,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        DeviceSnapshot::from_set_custom_name_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Devices);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = updateDeviceCapabilities)]
    pub async fn update_device_capabilities(
        &mut self,
        device_id: String,
        capabilities: JsValue,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                UPDATE_DEVICE_CAPABILITIES_MUTATION,
                json!({
                    "input": {
                        "deviceId": device_id,
                        "capabilities": js_to_json(capabilities)?,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        DeviceSnapshot::from_update_capabilities_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Devices);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadLibraryRoots)]
    pub async fn load_library_roots(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_LIBRARY_ROOTS_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::LibraryRoots);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadLibraryIngestCandidates)]
    pub async fn load_library_ingest_candidates(
        &mut self,
        root_id: Option<String>,
        page: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let variables = json!({
            "rootId": root_id,
            "page": page.map(js_to_json).transpose()?.unwrap_or(Value::Null),
        });
        let data = self
            .graphql(
                LOAD_LIBRARY_INGEST_CANDIDATES_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::LibraryRoots);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadLibraryEventHistory)]
    pub async fn load_library_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LIBRARY_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        LibraryEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::LibraryRoots);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadArtifactEventHistory)]
    pub async fn load_artifact_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                ARTIFACT_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        ArtifactEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Artifacts);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPrimaryArtworkEventHistory)]
    pub async fn load_primary_artwork_event_history(
        &mut self,
        input: JsValue,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PRIMARY_ARTWORK_EVENT_HISTORY_QUERY,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        PrimaryArtworkEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Artwork);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadCollectionEventHistory)]
    pub async fn load_collection_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                COLLECTION_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        CollectionEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Collections);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadDeviceEventHistory)]
    pub async fn load_device_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                DEVICE_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        DeviceEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Devices);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSessionEventHistory)]
    pub async fn load_session_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SESSION_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        SessionEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Identity);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadJobEventHistory)]
    pub async fn load_job_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                JOB_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        JobEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Jobs);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Operations);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadOperationsEventHistory)]
    pub async fn load_operations_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                OPERATIONS_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        OperationsEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Operations);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadDisplayPreferencesEventHistory)]
    pub async fn load_display_preferences_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        DisplayPreferencesEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Personalization);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadUserItemDataEventHistory)]
    pub async fn load_user_item_data_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                USER_ITEM_DATA_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Personalization);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlaylistEventHistory)]
    pub async fn load_playlist_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PLAYLIST_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaylistEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Playlists);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlayerLibraries)]
    pub async fn load_player_libraries(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PLAYER_LIBRARIES_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadDiscoveryCatalog)]
    pub async fn load_discovery_catalog(&mut self, kind: Option<String>, offset: u32) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::DISCOVERY_CATALOG_QUERY,json!({"kind":kind,"offset":offset}),Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }
    #[wasm_bindgen(js_name = loadDiscoveryCategories)]
    pub async fn load_discovery_categories(&mut self, kind: Option<String>) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::DISCOVERY_CATEGORIES_QUERY,json!({"kind":kind}),Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }
    #[wasm_bindgen(js_name = loadDiscoveryCategory)]
    pub async fn load_discovery_category(&mut self, category_id: String, kind: Option<String>) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::DISCOVERY_CATEGORY_QUERY,json!({"categoryId":category_id,"kind":kind}),Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }
    #[wasm_bindgen(js_name = loadDiscoveryHome)]
    pub async fn load_discovery_home(&mut self, kind: Option<String>) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::DISCOVERY_HOME_QUERY,json!({"kind":kind}),Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }
    #[wasm_bindgen(js_name = loadDiscoveryNavigation)]
    pub async fn load_discovery_navigation(&mut self) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::DISCOVERY_NAVIGATION_QUERY,json!({}),Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }
    #[wasm_bindgen(js_name = loadRecommendations)]
    pub async fn load_recommendations(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::RECOMMENDATIONS_QUERY, json!({"input":js_to_json(input)?}), Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = recordRecommendationInteractions)]
    pub async fn record_recommendation_interactions(&mut self, events: JsValue) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::RECOMMENDATION_INTERACTIONS_MUTATION, json!({"events":js_to_json(events)?}), Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadRecommendationInsights)]
    pub async fn load_recommendation_insights(&mut self) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::RECOMMENDATION_INSIGHTS_QUERY, json!({}), Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadRecommendationTarget)]
    pub async fn load_recommendation_target(&mut self, item_ref: String) -> Result<JsValue, JsValue> {
        let data=self.graphql(volt_client_core::personalization::recommendations::RECOMMENDATION_TARGET_QUERY, json!({"itemRef":item_ref}), Some(self.current_access_token()?)).await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlayerHome)]
    pub async fn load_player_home(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PLAYER_HOME_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlayerLibrary)]
    pub async fn load_player_library(
        &mut self,
        library_slug: String,
        page: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let variables = json!({
            "slug": library_slug,
            "page": page.map(js_to_json).transpose()?.unwrap_or(Value::Null),
        });
        let data = self
            .graphql(
                LOAD_WEB_PLAYER_LIBRARY_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    /// The cards of chosen titles of a library, in the order given.
    #[wasm_bindgen(js_name = loadPlayerLibraryTitles)]
    pub async fn load_player_library_titles(
        &self,
        library_slug: String,
        title_refs: Vec<String>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PLAYER_LIBRARY_TITLES_QUERY,
                json!({ "slug": library_slug, "titleRefs": title_refs }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlayerSearch)]
    pub async fn load_player_search(
        &mut self,
        query: String,
        page: Option<JsValue>,
        favorites_only: Option<bool>,
    ) -> Result<JsValue, JsValue> {
        let variables = json!({
            "query": query,
            "favoritesOnly": favorites_only.unwrap_or(false),
            "page": page.map(js_to_json).transpose()?.unwrap_or(Value::Null),
        });
        let data = self
            .graphql(
                LOAD_PLAYER_SEARCH_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlayerTitle)]
    pub async fn load_player_title(
        &mut self,
        library_slug: String,
        title_slug: String,
    ) -> Result<JsValue, JsValue> {
        let variables = json!({
            "librarySlug": library_slug,
            "titleSlug": title_slug,
        });
        let data = self
            .graphql(
                LOAD_PLAYER_TITLE_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlayerSeason)]
    pub async fn load_player_season(
        &mut self,
        library_slug: String,
        title_slug: String,
        season_slug: String,
    ) -> Result<JsValue, JsValue> {
        let variables = json!({
            "librarySlug": library_slug,
            "titleSlug": title_slug,
            "seasonSlug": season_slug,
        });
        let data = self
            .graphql(
                LOAD_PLAYER_SEASON_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlayableForWatch)]
    pub async fn load_playable_for_watch(&self, playable_ref: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PLAYABLE_FOR_WATCH_QUERY,
                json!({ "playableRef": playable_ref }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPrimaryArtwork)]
    pub async fn load_primary_artwork(&self, item_id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PRIMARY_ARTWORK_QUERY,
                json!({ "itemId": item_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPrimaryArtworkForItem)]
    pub async fn load_primary_artwork_for_item(
        &self,
        item_ref: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY,
                json!({ "itemRef": item_ref }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPrimaryArtworkForPlayable)]
    pub async fn load_primary_artwork_for_playable(
        &self,
        playable_ref: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY,
                json!({ "playableRef": playable_ref }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = clearPrimaryArtwork)]
    pub async fn clear_primary_artwork(&mut self, item_id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                CLEAR_PRIMARY_ARTWORK_MUTATION,
                json!({ "itemId": item_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Artwork);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Library);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSubtitles)]
    pub async fn load_subtitles(&self, item_id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_SUBTITLES_QUERY,
                json!({ "itemId": item_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadTrickplayTiles)]
    pub async fn load_trickplay_tiles(
        &self,
        item_id: String,
        media_source_id: Option<String>,
        width: u32,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_TRICKPLAY_TILES_QUERY,
                json!({
                    "itemId": item_id,
                    "mediaSourceId": media_source_id,
                    "width": width,
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSeekArtifact)]
    pub async fn load_seek_artifact(
        &self,
        item_id: String,
        media_source_id: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_SEEK_ARTIFACT_QUERY,
                json!({
                    "itemId": item_id,
                    "mediaSourceId": media_source_id,
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = deleteSubtitleArtifact)]
    pub async fn delete_subtitle_artifact(
        &mut self,
        item_id: String,
        stream_index: u32,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                DELETE_SUBTITLE_ARTIFACT_MUTATION,
                json!({
                    "input": {
                        "itemId": item_id,
                        "streamIndex": stream_index,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Artifacts);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadDisplayPreferences)]
    pub async fn load_display_preferences(
        &mut self,
        display_preferences_id: String,
        client: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_DISPLAY_PREFERENCES_QUERY,
                json!({
                    "displayPreferencesId": display_preferences_id,
                    "client": client,
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        DisplayPreferencesSnapshot::from_display_preferences_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = saveDisplayPreferences)]
    pub async fn save_display_preferences(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SAVE_DISPLAY_PREFERENCES_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        DisplayPreferencesSnapshot::from_save_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadUserItemData)]
    pub async fn load_user_item_data(&mut self, item_ref: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_USER_ITEM_DATA_QUERY,
                json!({ "itemRef": item_ref }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataSnapshot::from_user_item_data_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadUserItemDataForPlayable)]
    pub async fn load_user_item_data_for_playable(
        &mut self,
        playable_ref: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_USER_ITEM_DATA_FOR_PLAYABLE_QUERY,
                json!({ "playableRef": playable_ref }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataSnapshot::from_user_item_data_for_playable_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserItemFavorite)]
    pub async fn set_user_item_favorite(
        &mut self,
        item_ref: String,
        is_favorite: bool,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_USER_ITEM_FAVORITE_MUTATION,
                json!({
                    "input": {
                        "itemRef": item_ref,
                        "isFavorite": is_favorite,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataSnapshot::from_set_favorite_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserItemFavoriteForPlayable)]
    pub async fn set_user_item_favorite_for_playable(
        &mut self,
        playable_ref: String,
        is_favorite: bool,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION,
                json!({
                    "input": {
                        "playableRef": playable_ref,
                        "isFavorite": is_favorite,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataSnapshot::from_set_favorite_for_playable_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserItemPlayed)]
    pub async fn set_user_item_played(
        &mut self,
        item_ref: String,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_USER_ITEM_PLAYED_MUTATION,
                json!({
                    "input": {
                        "itemRef": item_ref,
                        "played": played,
                        "lastPlayedAtMs": last_played_at_ms,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataSnapshot::from_set_played_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    /// Marks several movies or episodes, such as a whole season, in one request.
    #[wasm_bindgen(js_name = setUserItemsPlayed)]
    pub async fn set_user_items_played(
        &mut self,
        item_refs: Vec<String>,
        played: bool,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_USER_ITEMS_PLAYED_MUTATION,
                json!({ "input": { "itemRefs": item_refs, "played": played } }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserItemPlayedForPlayable)]
    pub async fn set_user_item_played_for_playable(
        &mut self,
        playable_ref: String,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION,
                json!({
                    "input": {
                        "playableRef": playable_ref,
                        "played": played,
                        "lastPlayedAtMs": last_played_at_ms,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataSnapshot::from_set_played_for_playable_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserItemRating)]
    pub async fn set_user_item_rating(
        &mut self,
        item_ref: String,
        personal_rating: Option<f64>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_USER_ITEM_RATING_MUTATION,
                json!({
                    "input": {
                        "itemRef": item_ref,
                        "personalRating": personal_rating,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataSnapshot::from_set_rating_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserItemRatingForPlayable)]
    pub async fn set_user_item_rating_for_playable(
        &mut self,
        playable_ref: String,
        personal_rating: Option<f64>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION,
                json!({
                    "input": {
                        "playableRef": playable_ref,
                        "personalRating": personal_rating,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        UserItemDataSnapshot::from_set_rating_for_playable_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadWatch)]
    pub async fn load_watch(
        &self,
        playable_ref: String,
        start_mode: String,
        quality: Option<String>,
        track_preferences: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let quality = quality.unwrap_or_else(|| "auto".to_owned());
        let track_preferences = track_preferences.map(js_to_json).transpose()?;
        if let Some(session_id) = self.controller_playback_session_id() {
            let current_position_ms = self
                .playback_controller
                .borrow()
                .snapshot
                .logical_position_ms;
            let _ = self
                .end_playback_session(to_js_value(&json!({
                    "playbackSessionId": session_id,
                    "positionMs": current_position_ms,
                }))?)
                .await;
        }

        // Decoder probing only depends on the browser. Start it while the server
        // loads the title and its current bookmark.
        let profile_probe = self.start_playback_profile_probe();
        let playable_envelope = js_to_json(self.load_playable_for_watch(playable_ref).await?)?;
        let playable_snapshot = PlayableForWatchSnapshot::from_graphql_data(&playable_envelope)
            .map_err(|error| js_error(error.to_string()))?;
        let playable = PlayableForWatchSnapshot::graphql_value(&playable_envelope)
            .map_err(|error| js_error(error.to_string()))?
            .clone();
        let playback_rate = self
            .stored_playback_rate()
            .await
            .unwrap_or(DEFAULT_PLAYBACK_RATE);
        let autoplay_next_enabled = self
            .stored_autoplay_next_enabled()
            .await
            .unwrap_or(DEFAULT_AUTOPLAY_NEXT_ENABLED);
        {
            let mut controller = self.playback_controller.borrow_mut();
            let playback_generation = controller.snapshot.playback_generation;
            let media_mount_version = controller.snapshot.media_mount_version;
            controller.snapshot = PlaybackControllerSnapshot {
                playable: Some(playable.clone()),
                next_up_entry: controller.next_up_entry_for(&playable),
                autoplay_next_enabled,
                playback_rate,
                quality_preference: quality.clone(),
                logical_position_ms: playable_bookmark_position_ms(&playable).unwrap_or(0),
                logical_runtime_ms: playable_runtime_ms(&playable),
                current_chapter_index: chapter_index_for_position_value(
                    playable_chapters(Some(&playable)),
                    playable_bookmark_position_ms(&playable).unwrap_or(0),
                ),
                phase: PlaybackControllerPhase::Starting,
                paused: false,
                chrome_visible: true,
                playback_generation,
                media_mount_version,
                ..PlaybackControllerSnapshot::default()
            };
        }
        self.emit(RuntimeEventKind::PlaybackControllerChanged);

        let playback_profile = playback_quality::profile_for_quality(js_to_json(profile_probe?.await?)?, &quality)
            .map_err(js_error)?;
        let mut decision_envelope = js_to_json(
            self.playback_decision(to_js_value(&json!({
                "mediaId": playable_snapshot.media_id,
                "playbackProfile": playback_profile.clone(),
            }))?)
            .await?,
        )?;
        // The first answer lists the file's tracks. Ask again only when this viewer
        // wants different ones, so playback starts once, on the right tracks.
        let (audio, subtitle) = track_preferences
            .zip(PlaybackDecisionSnapshot::graphql_value(&decision_envelope).ok())
            .map(|(preferences, decision)| {
                track_preferences::preferred_tracks(decision, &preferences)
            })
            .unwrap_or_default();
        if audio.is_some() || subtitle.is_some() {
            decision_envelope = js_to_json(
                self.playback_decision(to_js_value(&json!({
                    "mediaId": playable_snapshot.media_id,
                    // Track numbers belong to the file that listed them.
                    "mediaSourceId": decided_media_source_id(&decision_envelope),
                    "playbackProfile": playback_profile.clone(),
                    "selectedAudioTrackIndex": audio,
                    "selectedSubtitleTrackIndex": subtitle,
                }))?)
                .await?,
            )?;
        }
        if let Some(reduced) = self.conversion_profile(&playback_profile, &decision_envelope, &quality) {
            decision_envelope = js_to_json(
                self.playback_decision(to_js_value(&json!({
                    "mediaId": playable_snapshot.media_id,
                    "mediaSourceId": decided_media_source_id(&decision_envelope),
                    "playbackProfile": reduced,
                    "selectedAudioTrackIndex": audio,
                    "selectedSubtitleTrackIndex": subtitle,
                }))?)
                .await?,
            )?;
        }
        let decision_snapshot = PlaybackDecisionSnapshot::from_graphql_data(&decision_envelope)
            .map_err(|error| js_error(error.to_string()))?;
        let decision = PlaybackDecisionSnapshot::graphql_value(&decision_envelope)
            .map_err(|error| js_error(error.to_string()))?
            .clone();
        playback_quality::validate_decision(&decision, &quality).map_err(js_error)?;
        let start_position_ms = match start_mode.as_str() {
            "beginning" => 0,
            _ => playable_resume_position_ms(&playable).unwrap_or(0),
        };
        let playback_envelope = js_to_json(
            self.start_playback(to_js_value(&json!({
                "decisionId": decision_snapshot.id,
                "startPositionMs": start_position_ms,
            }))?)
            .await?,
        )?;
        PlaybackControlPayloadSnapshot::from_start_graphql_data(&playback_envelope)
            .map_err(|error| js_error(error.to_string()))?;
        let playback = PlaybackControlPayloadSnapshot::start_graphql_value(&playback_envelope)
            .map_err(|error| js_error(error.to_string()))?
            .clone();
        let attach_strategy = playback_attach_strategy(&playback_profile, &playback);
        let logical_position_ms =
            playback_requested_position_ms(&playback).unwrap_or(start_position_ms);
        let logical_runtime_ms =
            playback_runtime_ms(&playback).or_else(|| playable_runtime_ms(&playable));
        let desired_media_time_ms = playback_desired_media_time_ms(&playback, logical_position_ms);
        let pending_client_offset_ms = playback_pending_client_offset_ms(&playback);
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.playable = Some(playable.clone());
            controller.snapshot.decision = Some(decision);
            controller.snapshot.playback = Some(playback.clone());
            controller.snapshot.attach_strategy = Some(attach_strategy);
            controller.snapshot.phase = if logical_position_ms > 0 {
                PlaybackControllerPhase::Recovering
            } else {
                PlaybackControllerPhase::Starting
            };
            controller.snapshot.paused = false;
            controller.snapshot.logical_position_ms = logical_position_ms;
            controller.snapshot.logical_runtime_ms = logical_runtime_ms;
            controller.snapshot.scrub_preview_position_ms = None;
            controller.snapshot.pending_direct_seek_position_ms = None;
            controller.snapshot.buffered_ranges.clear();
            controller.snapshot.selected_audio_track_index =
                json_u32_at(&playback, "/session/selectedAudioTrackIndex");
            controller.snapshot.selected_subtitle_track_index =
                json_u32_at(&playback, "/session/selectedSubtitleTrackIndex");
            controller.snapshot.current_chapter_index = chapter_index_for_position_value(
                playable_chapters(Some(&playable)),
                logical_position_ms,
            );
            controller.snapshot.error = None;
            controller.snapshot.seek_alignment = json_string_at(&playback, "/seekAlignment");
            controller.snapshot.playback_action_required = false;
            controller.snapshot.next_up_entry = controller.next_up_entry_for(&playable);
            controller.snapshot.autoplay_next_canceled = false;
            controller.snapshot.desired_media_time_ms = desired_media_time_ms;
            controller.snapshot.pending_client_offset_ms = pending_client_offset_ms;
            controller.next_up_post_end = false;
            controller.next_up_countdown_deadline_ms = None;
            controller.advance_playback_mount_cycle();
        }
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = togglePause)]
    pub fn toggle_pause(&self) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.paused = !controller.snapshot.paused;
        controller.snapshot.phase = if controller.snapshot.paused {
            PlaybackControllerPhase::Paused
        } else {
            PlaybackControllerPhase::Playing
        };
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = beginScrub)]
    pub fn begin_scrub(&self, position_ms: f64) -> Result<JsValue, JsValue> {
        let bounded_position_ms = self.bound_position_ms(js_position_ms(position_ms));
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.scrub_preview_position_ms = Some(bounded_position_ms);
        controller.snapshot.chrome_visible = true;
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = updateScrub)]
    pub fn update_scrub(&self, position_ms: f64) -> Result<JsValue, JsValue> {
        self.begin_scrub(position_ms)
    }

    #[wasm_bindgen(js_name = commitScrub)]
    pub async fn commit_scrub(&mut self) -> Result<JsValue, JsValue> {
        let next_position_ms = self
            .playback_controller
            .borrow()
            .snapshot
            .scrub_preview_position_ms
            .unwrap_or_else(|| {
                self.playback_controller
                    .borrow()
                    .snapshot
                    .logical_position_ms
            });
        self.seek_to(next_position_ms as f64).await
    }

    #[wasm_bindgen(js_name = cancelScrub)]
    pub fn cancel_scrub(&self) -> Result<JsValue, JsValue> {
        self.playback_controller
            .borrow_mut()
            .snapshot
            .scrub_preview_position_ms = None;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = seekTo)]
    pub async fn seek_to(&mut self, position_ms: f64) -> Result<JsValue, JsValue> {
        let bounded_position_ms = self.bound_position_ms(js_position_ms(position_ms));
        let Some(playback) = self.playback_controller.borrow().snapshot.playback.clone() else {
            return self.playback_controller_snapshot();
        };
        if playback_has_native_timeline(&playback) {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.pending_direct_seek_position_ms = Some(bounded_position_ms);
            controller.snapshot.scrub_preview_position_ms = None;
            controller.snapshot.logical_position_ms = bounded_position_ms;
            controller.snapshot.current_chapter_index = chapter_index_for_position_value(
                playable_chapters(controller.snapshot.playable.as_ref()),
                bounded_position_ms,
            );
            controller.snapshot.phase = PlaybackControllerPhase::Seeking;
            controller.snapshot.error = None;
            controller.snapshot.desired_media_time_ms = Some(bounded_position_ms);
            controller.snapshot.pending_client_offset_ms = None;
            controller.next_up_post_end = false;
            controller.next_up_countdown_deadline_ms = None;
            drop(controller);
            self.reconcile_next_up_overlay_state()?;
            self.emit(RuntimeEventKind::PlaybackControllerChanged);
            return self.playback_controller_snapshot();
        }

        let session_id = json_string_at(&playback, "/session/id")
            .ok_or_else(|| js_error("playback session is missing id"))?;
        // The HLS element's clock is relative to this lease's media origin.
        // Reuse decoded/downloaded media only if the currently attached element confirms it.
        if let (Some(lease_id), Some(media_time_ms)) = (
            json_string_at(&playback, "/lease/id"),
            bounded_position_ms.checked_sub(json_u64_at(&playback, "/lease/mediaTimeOriginMs").unwrap_or(0)),
        ) {
            let applied = call_js_method(
                &self.browser,
                "trySeekBuffered",
                &JsValue::from_str(&lease_id),
                &JsValue::from_f64(media_time_ms as f64),
            );
            if applied.ok().and_then(|value| value.as_bool()) == Some(true) {
                return self.bridge_direct_seek_applied(bounded_position_ms as f64);
            }
        }
        let seek_envelope = js_to_json(
            self.seek_playback_session(to_js_value(&json!({
                "playbackSessionId": session_id,
                "positionMs": bounded_position_ms,
            }))?)
            .await?,
        )?;
        PlaybackControlPayloadSnapshot::from_seek_graphql_data(&seek_envelope)
            .map_err(|error| js_error(error.to_string()))?;
        let next_playback = PlaybackControlPayloadSnapshot::seek_graphql_value(&seek_envelope)
            .map_err(|error| js_error(error.to_string()))?
            .clone();
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.playback = Some(next_playback.clone());
            controller.snapshot.attach_strategy = controller
                .snapshot
                .attach_strategy
                .or(Some(PlaybackAttachStrategy::HlsJs));
            controller.snapshot.phase = PlaybackControllerPhase::Seeking;
            controller.snapshot.paused = false;
            controller.snapshot.logical_position_ms =
                playback_requested_position_ms(&next_playback).unwrap_or(bounded_position_ms);
            controller.snapshot.logical_runtime_ms =
                playback_runtime_ms(&next_playback).or(controller.snapshot.logical_runtime_ms);
            controller.snapshot.scrub_preview_position_ms = None;
            controller.snapshot.pending_direct_seek_position_ms = None;
            controller.snapshot.buffered_ranges.clear();
            controller.snapshot.selected_audio_track_index =
                json_u32_at(&next_playback, "/session/selectedAudioTrackIndex");
            controller.snapshot.selected_subtitle_track_index =
                json_u32_at(&next_playback, "/session/selectedSubtitleTrackIndex");
            controller.snapshot.current_chapter_index = chapter_index_for_position_value(
                playable_chapters(controller.snapshot.playable.as_ref()),
                controller.snapshot.logical_position_ms,
            );
            controller.snapshot.error = None;
            controller.snapshot.seek_alignment = json_string_at(&next_playback, "/seekAlignment");
            controller.snapshot.playback_action_required = false;
            controller.snapshot.desired_media_time_ms =
                playback_desired_media_time_ms(&next_playback, bounded_position_ms);
            controller.snapshot.pending_client_offset_ms =
                playback_pending_client_offset_ms(&next_playback);
            controller.next_up_post_end = false;
            controller.next_up_countdown_deadline_ms = None;
            controller.advance_playback_mount_cycle();
        }
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = seekRelative)]
    pub async fn seek_relative(&mut self, delta_ms: f64) -> Result<JsValue, JsValue> {
        let delta_ms = js_delta_ms(delta_ms);
        let current_position_ms = self
            .playback_controller
            .borrow()
            .snapshot
            .scrub_preview_position_ms
            .unwrap_or_else(|| {
                self.playback_controller
                    .borrow()
                    .snapshot
                    .logical_position_ms
            });
        let next_position_ms = if delta_ms.is_negative() {
            current_position_ms.saturating_sub(delta_ms.unsigned_abs())
        } else {
            current_position_ms.saturating_add(delta_ms as u64)
        };
        self.seek_to(next_position_ms as f64).await
    }

    #[wasm_bindgen(js_name = seekToChapter)]
    pub async fn seek_to_chapter(&mut self, chapter_index: u32) -> Result<JsValue, JsValue> {
        let Some(playable) = self.playback_controller.borrow().snapshot.playable.clone() else {
            return self.playback_controller_snapshot();
        };
        let Some(chapter_position_ms) =
            chapter_start_position_ms(playable_chapters(Some(&playable)), chapter_index as usize)
        else {
            return self.playback_controller_snapshot();
        };
        self.seek_to(chapter_position_ms as f64).await
    }

    #[wasm_bindgen(js_name = setPlaybackRate)]
    pub async fn set_playback_rate(&mut self, rate: f64) -> Result<JsValue, JsValue> {
        let normalized_rate = normalize_playback_rate(rate);
        self.playback_controller.borrow_mut().snapshot.playback_rate = normalized_rate;
        storage_set(
            &self.storage,
            STORAGE_PLAYBACK_RATE_KEY,
            &normalized_rate.to_string(),
        )
        .await?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = setPlaybackQuality)]
    pub async fn set_playback_quality(&mut self, quality: String) -> Result<JsValue, JsValue> {
        let (audio, subtitle) = {
            let controller = self.playback_controller.borrow();
            (controller.snapshot.selected_audio_track_index, controller.snapshot.selected_subtitle_track_index)
        };
        self.restart_playback_with_quality(audio, subtitle, Some(quality), None)
            .await
    }

    #[wasm_bindgen(js_name = recoverPlaybackLease)]
    pub async fn recover_playback_lease(
        &mut self,
        lease_id: String,
        position_ms: f64,
    ) -> Result<JsValue, JsValue> {
        let (audio, subtitle) = {
            let controller = self.playback_controller.borrow();
            let snapshot = &controller.snapshot;
            let current_lease_id = snapshot
                .playback
                .as_ref()
                .and_then(|playback| json_string_at(playback, "/lease/id"));
            if current_lease_id.as_deref() != Some(lease_id.as_str()) {
                return to_js_value(snapshot);
            }
            (snapshot.selected_audio_track_index, snapshot.selected_subtitle_track_index)
        };
        let position_ms = self.bound_position_ms(js_position_ms(position_ms));
        self.restart_playback_with_quality(audio, subtitle, None, Some(position_ms))
            .await
    }

    #[wasm_bindgen(js_name = setAudioTrack)]
    pub async fn set_audio_track(&mut self, track_index: Option<u32>) -> Result<JsValue, JsValue> {
        self.playback_controller
            .borrow_mut()
            .snapshot
            .selected_audio_track_index = track_index;
        let selected_subtitle_track_index = self
            .playback_controller
            .borrow()
            .snapshot
            .selected_subtitle_track_index;
        let requires_restart = self.audio_track_change_requires_restart();
        if self
            .playback_controller
            .borrow()
            .snapshot
            .playback
            .is_none()
            || !requires_restart
        {
            self.emit(RuntimeEventKind::PlaybackControllerChanged);
            return self.playback_controller_snapshot();
        }
        self.restart_playback_with_tracks(track_index, selected_subtitle_track_index)
            .await
    }

    #[wasm_bindgen(js_name = setSubtitleTrack)]
    pub async fn set_subtitle_track(
        &mut self,
        track_index: Option<u32>,
    ) -> Result<JsValue, JsValue> {
        let current_track_index = self
            .playback_controller
            .borrow()
            .snapshot
            .selected_subtitle_track_index;
        self.playback_controller
            .borrow_mut()
            .snapshot
            .selected_subtitle_track_index = track_index;
        let requires_restart =
            self.subtitle_track_change_requires_restart(current_track_index, track_index);
        let selected_audio_track_index = self
            .playback_controller
            .borrow()
            .snapshot
            .selected_audio_track_index;
        if self
            .playback_controller
            .borrow()
            .snapshot
            .playback
            .is_none()
            || !requires_restart
        {
            self.emit(RuntimeEventKind::PlaybackControllerChanged);
            return self.playback_controller_snapshot();
        }
        self.restart_playback_with_tracks(selected_audio_track_index, track_index)
            .await
    }

    #[wasm_bindgen(js_name = showChrome)]
    pub fn show_chrome(&self) -> Result<JsValue, JsValue> {
        self.playback_controller
            .borrow_mut()
            .snapshot
            .chrome_visible = true;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = hideChrome)]
    pub fn hide_chrome(&self) -> Result<JsValue, JsValue> {
        let pinned = self.playback_controller.borrow().snapshot.chrome_pinned;
        if pinned {
            return self.playback_controller_snapshot();
        }
        self.playback_controller
            .borrow_mut()
            .snapshot
            .chrome_visible = false;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = setChromePinned)]
    pub fn set_chrome_pinned(&self, pinned: bool) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.chrome_pinned = pinned;
        if pinned {
            controller.snapshot.chrome_visible = true;
        }
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = setAutoplayNextEnabled)]
    pub async fn set_autoplay_next_enabled(&mut self, enabled: bool) -> Result<JsValue, JsValue> {
        storage_set(
            &self.storage,
            STORAGE_AUTOPLAY_NEXT_KEY,
            if enabled { "true" } else { "false" },
        )
        .await?;
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.autoplay_next_enabled = enabled;
            if !enabled {
                controller.snapshot.next_up_countdown_ms = None;
                controller.next_up_countdown_deadline_ms = None;
            }
        }
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = dismissNextUpForCurrentPlayable)]
    pub fn dismiss_next_up_for_current_playable(&self) -> Result<JsValue, JsValue> {
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.autoplay_next_canceled = true;
            controller.snapshot.next_up_countdown_ms = None;
            controller.next_up_countdown_deadline_ms = None;
            controller.snapshot.chrome_visible = true;
        }
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    /// Follows a playlist: `entry` plays after `playable_ref`, or nothing does.
    #[wasm_bindgen(js_name = setQueuedNext)]
    pub fn set_queued_next(
        &self,
        playable_ref: String,
        entry: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let entry = entry
            .map(serde_wasm_bindgen::from_value::<Value>)
            .transpose()?
            .filter(|entry| !entry.is_null());
        self.replace_queued_next(Some((playable_ref, entry)))
    }

    /// Goes back to the show's own next episode.
    #[wasm_bindgen(js_name = clearQueuedNext)]
    pub fn clear_queued_next(&self) -> Result<JsValue, JsValue> {
        self.replace_queued_next(None)
    }

    #[wasm_bindgen(js_name = playNextPlayable)]
    pub async fn play_next_playable(
        &mut self,
        track_preferences: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let Some(next_playable_ref) = self
            .playback_controller
            .borrow()
            .snapshot
            .next_up_entry
            .as_ref()
            .and_then(next_up_entry_playable_ref)
        else {
            return self.playback_controller_snapshot();
        };

        self.clear_autoplay_next_timer();
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.autoplay_next_canceled = false;
            controller.snapshot.next_up_visible = false;
            controller.snapshot.next_up_countdown_ms = None;
            controller.next_up_post_end = false;
            controller.next_up_countdown_deadline_ms = None;
        }

        let quality = self.playback_controller.borrow().snapshot.quality_preference.clone();
        self.load_watch(next_playable_ref, "beginning".to_owned(), Some(quality), track_preferences)
            .await
    }

    #[wasm_bindgen(js_name = stopPlayback)]
    pub async fn stop_playback(&mut self) -> Result<JsValue, JsValue> {
        self.stop_current_playback().await?;
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgePlaybackStarted)]
    pub fn bridge_playback_started(&self) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.paused = false;
        controller.snapshot.phase = PlaybackControllerPhase::Playing;
        controller.snapshot.error = None;
        controller.snapshot.playback_action_required = false;
        controller.snapshot.desired_media_time_ms = None;
        controller.next_up_post_end = false;
        controller.next_up_countdown_deadline_ms = None;
        controller.snapshot.next_up_countdown_ms = None;
        drop(controller);
        self.clear_autoplay_next_timer();
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgePlaybackPaused)]
    pub fn bridge_playback_paused(&self) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.paused = true;
        if controller.snapshot.playback.is_some() {
            controller.snapshot.phase = PlaybackControllerPhase::Paused;
        }
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgePlaybackActionRequired)]
    pub fn bridge_playback_action_required(
        &self,
        message: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.playback_action_required = true;
        controller.snapshot.paused = true;
        controller.snapshot.phase = PlaybackControllerPhase::Paused;
        controller.snapshot.error = message.map(|message| PlaybackControllerErrorSnapshot {
            message,
            recoverable: true,
            code: Some("playback_action_required".to_owned()),
        });
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgePlaybackRecovering)]
    pub fn bridge_playback_recovering(&self, message: Option<String>) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.phase = PlaybackControllerPhase::Recovering;
        controller.snapshot.error = message.map(|message| PlaybackControllerErrorSnapshot {
            message,
            recoverable: true,
            code: Some("playback_recovering".to_owned()),
        });
        controller.snapshot.chrome_visible = true;
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgePlaybackRecovered)]
    pub fn bridge_playback_recovered(&self) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.error = None;
        controller.snapshot.phase = if controller.snapshot.paused {
            PlaybackControllerPhase::Paused
        } else {
            PlaybackControllerPhase::Playing
        };
        controller.snapshot.desired_media_time_ms = None;
        controller.snapshot.pending_client_offset_ms = None;
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgePlaybackEnded)]
    pub fn bridge_playback_ended(&self) -> Result<JsValue, JsValue> {
        {
            let mut controller = self.playback_controller.borrow_mut();
            if let Some(runtime_ms) = controller.snapshot.logical_runtime_ms {
                controller.snapshot.logical_position_ms = runtime_ms;
                controller.snapshot.current_chapter_index = chapter_index_for_position_value(
                    playable_chapters(controller.snapshot.playable.as_ref()),
                    runtime_ms,
                );
            }
            controller.snapshot.paused = true;
            controller.snapshot.phase = PlaybackControllerPhase::Paused;
            controller.snapshot.chrome_visible = true;
            controller.snapshot.error = None;
            controller.snapshot.playback_action_required = false;
            controller.next_up_post_end = true;
        }
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgePlaybackFatalError)]
    pub fn bridge_playback_fatal_error(
        &self,
        message: String,
        code: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.error = Some(PlaybackControllerErrorSnapshot {
            message,
            recoverable: false,
            code,
        });
        controller.snapshot.phase = PlaybackControllerPhase::Failed;
        controller.snapshot.playback_action_required = false;
        controller.snapshot.next_up_countdown_ms = None;
        controller.next_up_post_end = false;
        controller.next_up_countdown_deadline_ms = None;
        drop(controller);
        self.clear_autoplay_next_timer();
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgeMediaMounted)]
    pub fn bridge_media_mounted(&self) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        if controller.snapshot.phase != PlaybackControllerPhase::Idle {
            controller.snapshot.error = None;
            controller.snapshot.chrome_visible = true;
        }
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgeManifestParsed)]
    pub fn bridge_manifest_parsed(&self) -> Result<JsValue, JsValue> {
        let mut controller = self.playback_controller.borrow_mut();
        if matches!(
            controller.snapshot.phase,
            PlaybackControllerPhase::Starting | PlaybackControllerPhase::Seeking
        ) {
            controller.snapshot.phase = PlaybackControllerPhase::Recovering;
        }
        controller.snapshot.error = None;
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgeTimeUpdate)]
    pub fn bridge_time_update(
        &self,
        current_time_ms: f64,
        buffered_end_ms: f64,
    ) -> Result<JsValue, JsValue> {
        let current_time_ms = js_position_ms(current_time_ms);
        let buffered_end_ms = js_position_ms(buffered_end_ms);
        let Some(playback) = self.playback_controller.borrow().snapshot.playback.clone() else {
            return self.playback_controller_snapshot();
        };
        let logical_position_ms = logical_position_from_media_time(&playback, current_time_ms);
        let buffered_range_end_ms = logical_position_from_media_time(&playback, buffered_end_ms);
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.logical_position_ms = logical_position_ms;
        controller.snapshot.logical_runtime_ms =
            playback_runtime_ms(&playback).or(controller.snapshot.logical_runtime_ms);
        controller.snapshot.current_chapter_index = chapter_index_for_position_value(
            playable_chapters(controller.snapshot.playable.as_ref()),
            logical_position_ms,
        );
        controller.snapshot.buffered_ranges = vec![PlaybackBufferedRangeSnapshot {
            start_ms: logical_position_ms,
            end_ms: buffered_range_end_ms.max(logical_position_ms),
        }];
        controller.snapshot.error = None;
        controller.snapshot.desired_media_time_ms = None;
        if matches!(
            controller.snapshot.phase,
            PlaybackControllerPhase::Starting
                | PlaybackControllerPhase::Seeking
                | PlaybackControllerPhase::Recovering
        ) {
            controller.snapshot.phase = if controller.snapshot.paused {
                PlaybackControllerPhase::Paused
            } else {
                PlaybackControllerPhase::Playing
            };
        }
        drop(controller);
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgeDirectSeekApplied)]
    pub fn bridge_direct_seek_applied(&self, current_time_ms: f64) -> Result<JsValue, JsValue> {
        let current_time_ms = js_position_ms(current_time_ms);
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.logical_position_ms = current_time_ms;
            controller.snapshot.pending_direct_seek_position_ms = None;
            controller.snapshot.pending_client_offset_ms = None;
            controller.snapshot.scrub_preview_position_ms = None;
            controller.snapshot.current_chapter_index = chapter_index_for_position_value(
                playable_chapters(controller.snapshot.playable.as_ref()),
                current_time_ms,
            );
            controller.snapshot.phase = if controller.snapshot.paused {
                PlaybackControllerPhase::Paused
            } else {
                PlaybackControllerPhase::Playing
            };
            controller.snapshot.desired_media_time_ms = None;
            controller.next_up_post_end = false;
            controller.next_up_countdown_deadline_ms = None;
        }
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgeHlsFatalError)]
    pub fn bridge_hls_fatal_error(
        &self,
        error_type: String,
        details: Option<String>,
        status_code: Option<u16>,
    ) -> Result<JsValue, JsValue> {
        let message = details
            .clone()
            .unwrap_or_else(|| "HLS playback failed.".to_owned());
        let recoverable = status_code.is_none_or(|status| status >= 500)
            && (error_type == "mediaError"
                || error_type == "networkError"
                || details
                    .as_deref()
                    .is_some_and(is_retryable_hls_error_detail));
        let mut controller = self.playback_controller.borrow_mut();
        controller.snapshot.error = Some(PlaybackControllerErrorSnapshot {
            message,
            recoverable,
            code: Some(format!("hls:{}", error_type)),
        });
        controller.snapshot.phase = if recoverable {
            PlaybackControllerPhase::Recovering
        } else {
            PlaybackControllerPhase::Failed
        };
        controller.snapshot.chrome_visible = true;
        drop(controller);
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    #[wasm_bindgen(js_name = bridgeHlsRecovered)]
    pub fn bridge_hls_recovered(&self) -> Result<JsValue, JsValue> {
        self.bridge_playback_recovered()
    }

    #[wasm_bindgen(js_name = loadMovies)]
    pub async fn load_movies(&mut self, page: Option<JsValue>) -> Result<JsValue, JsValue> {
        let variables = json!({
            "page": page.map(js_to_json).transpose()?.unwrap_or(Value::Null),
        });
        let data = self
            .graphql(
                LOAD_MOVIES_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadMovie)]
    pub async fn load_movie(&mut self, movie_id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_MOVIE_QUERY,
                json!({ "id": movie_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSeriesList)]
    pub async fn load_series_list(&mut self, page: Option<JsValue>) -> Result<JsValue, JsValue> {
        let variables = json!({
            "page": page.map(js_to_json).transpose()?.unwrap_or(Value::Null),
        });
        let data = self
            .graphql(
                LOAD_SERIES_LIST_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSeriesDetail)]
    pub async fn load_series_detail(&mut self, series_id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_SERIES_DETAIL_QUERY,
                json!({ "id": series_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlaybackBookmark)]
    pub async fn load_playback_bookmark(&self, media_id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PLAYBACK_BOOKMARK_QUERY,
                json!({ "mediaId": media_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackBookmarkSnapshot::from_playback_bookmark_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlaybackBookmarkForPlayable)]
    pub async fn load_playback_bookmark_for_playable(
        &self,
        playable_ref: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_PLAYBACK_BOOKMARK_FOR_PLAYABLE_QUERY,
                json!({ "playableRef": playable_ref }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackBookmarkSnapshot::from_playback_bookmark_for_playable_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlaybackEventHistory)]
    pub async fn load_playback_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PLAYBACK_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Playback);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlaybackBookmarkEventHistory)]
    pub async fn load_playback_bookmark_event_history(
        &mut self,
        input: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY,
                json!({ "input": input.map(js_to_json).transpose()?.unwrap_or(Value::Null) }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackBookmarkEventHistoryBatch::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Playback);
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Personalization);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setPlaybackBookmarkPositionForPlayable)]
    pub async fn set_playback_bookmark_position_for_playable(
        &self,
        playable_ref: String,
        position_ms: u64,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION,
                json!({
                    "input": {
                        "playableRef": playable_ref,
                        "positionMs": position_ms,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackBookmarkSnapshot::from_set_position_for_playable_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = playbackDecision)]
    pub async fn playback_decision(&self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PLAYBACK_DECISION_QUERY,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadActivePlaybackSessions)]
    pub async fn load_active_playback_sessions(&self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                ACTIVE_PLAYBACK_SESSIONS_QUERY,
                js_to_json(input)?,
                Some(self.current_access_token()?),
            )
            .await?;
        ActivePlaybackSessionSnapshot::from_active_sessions_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadActivePlaybackSessionsForPlayable)]
    pub async fn load_active_playback_sessions_for_playable(
        &self,
        input: JsValue,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY,
                js_to_json(input)?,
                Some(self.current_access_token()?),
            )
            .await?;
        ActivePlaybackSessionSnapshot::from_active_sessions_for_playable_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadPlaybackSession)]
    pub async fn load_playback_session(&self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PLAYBACK_SESSION_QUERY,
                js_to_json(input)?,
                Some(self.current_access_token()?),
            )
            .await?;
        if data
            .get("playbackSession")
            .is_some_and(|value| value.is_null())
        {
            return to_js_value(&data);
        }
        PlaybackSessionSnapshot::from_playback_session_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = startPlayback)]
    pub async fn start_playback(&self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                START_PLAYBACK_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackControlPayloadSnapshot::from_start_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = seekPlaybackSession)]
    pub async fn seek_playback_session(&self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SEEK_PLAYBACK_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackControlPayloadSnapshot::from_seek_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = reportPlaybackProgress)]
    pub async fn report_playback_progress(&self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                REPORT_PLAYBACK_PROGRESS_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackSessionSnapshot::from_report_progress_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = pingPlaybackSession)]
    pub async fn ping_playback_session(&self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                PING_PLAYBACK_SESSION_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackSessionSnapshot::from_ping_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = endPlaybackSession)]
    pub async fn end_playback_session(&self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                END_PLAYBACK_SESSION_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        PlaybackSessionSnapshot::from_end_graphql_data(&data)
            .map_err(|error| js_error(error.to_string()))?;
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadAuditLog)]
    pub async fn load_audit_log(
        &mut self,
        filter: Option<JsValue>,
        page: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let variables = json!({
            "filter": filter.map(js_to_json).transpose()?.unwrap_or(Value::Null),
            "page": page.map(js_to_json).transpose()?.unwrap_or(Value::Null),
        });
        let data = self
            .graphql(
                LOAD_AUDIT_LOG_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadOperationsDashboard)]
    pub async fn load_operations_dashboard(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_OPERATIONS_DASHBOARD_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        OperationsDashboardQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Operations);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadEventLogStats)]
    pub async fn load_event_log_stats(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_EVENT_LOG_STATS_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        EventLogStatsQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Operations);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadMediaRuntimeStatus)]
    pub async fn load_media_runtime_status(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_MEDIA_RUNTIME_STATUS_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        MediaRuntimeStatusQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Operations);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadHardwareAccelerationStatus)]
    pub async fn load_hardware_acceleration_status(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_HARDWARE_ACCELERATION_STATUS_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        HardwareAccelerationStatusQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Operations);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = revalidateHardwareAcceleration)]
    pub async fn revalidate_hardware_acceleration(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                REVALIDATE_HARDWARE_ACCELERATION_MUTATION,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        RevalidateHardwareAccelerationSnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Operations);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setHardwareAccelerationPolicy)]
    pub async fn set_hardware_acceleration_policy(
        &mut self,
        input: JsValue,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SET_HARDWARE_ACCELERATION_POLICY_MUTATION,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        SetHardwareAccelerationPolicySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Operations);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadResourceHistory)]
    pub async fn load_resource_history(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let variables = json!({ "input": js_to_json(input)? });
        let data = self
            .graphql(
                LOAD_RESOURCE_HISTORY_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        ResourceHistoryQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Operations);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSearch)]
    pub async fn load_search(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SEARCH_QUERY,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        SearchQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Search);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSearchStatus)]
    pub async fn load_search_status(&mut self) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_SEARCH_STATUS_QUERY,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        SearchStatusQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Search);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadRequestHistory)]
    pub async fn load_request_history(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let variables = json!({ "input": js_to_json(input)? });
        let data = self
            .graphql(
                LOAD_REQUEST_HISTORY_QUERY,
                variables,
                Some(self.current_access_token()?),
            )
            .await?;
        RequestHistoryQuerySnapshot::from_graphql_data(&data).map_err(js_error_from)?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Operations);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserDisplayName)]
    pub async fn set_user_display_name(
        &mut self,
        user_id: String,
        display_name: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation SetUserDisplayName($userId: String!, $displayName: String!) {
                  setUserDisplayName(userId: $userId, displayName: $displayName) {
                    id
                    username
                    displayName
                    disabled
                    role
                  }
                }
                "#,
                json!({ "userId": user_id, "displayName": display_name }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Identity);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserRole)]
    pub async fn set_user_role(
        &mut self,
        user_id: String,
        role: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation SetUserRole($userId: String!, $role: AssignableRoleType!) {
                  setUserRole(userId: $userId, role: $role) {
                    id
                    username
                    displayName
                    disabled
                    role
                  }
                }
                "#,
                json!({ "userId": user_id, "role": role }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Identity);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserDisabled)]
    pub async fn set_user_disabled(
        &mut self,
        user_id: String,
        disabled: bool,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation SetUserDisabled($userId: String!, $disabled: Boolean!) {
                  setUserDisabled(userId: $userId, disabled: $disabled) {
                    id
                    username
                    displayName
                    disabled
                    role
                  }
                }
                "#,
                json!({ "userId": user_id, "disabled": disabled }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Identity);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserPolicy)]
    pub async fn set_user_policy(&mut self, input: JsValue) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation SetUserPolicy($input: SetUserPolicyInput!) {
                  setUserPolicy(input: $input) {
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
                  }
                }
                "#,
                json!({ "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Identity);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = changeMyPassword)]
    pub async fn change_my_password(
        &mut self,
        current_password: String,
        new_password: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                CHANGE_MY_PASSWORD_MUTATION,
                json!({
                    "input": {
                        "currentPassword": current_password,
                        "newPassword": new_password,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        let payload: SessionAuthenticationPayloadDto = serde_json::from_value(
            data.get("changeMyPassword")
                .cloned()
                .ok_or_else(|| js_error("missing changeMyPassword payload"))?,
        )
        .map_err(js_error_from)?;
        self.apply_browser_session(payload.try_into()?);
        storage_set(&self.storage, STORAGE_SESSION_HINT_KEY, "1").await?;
        self.start_admin_events_if_allowed().await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Identity);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setUserPassword)]
    pub async fn set_user_password(
        &mut self,
        user_id: String,
        new_password: String,
    ) -> Result<bool, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation SetUserPassword($input: SetUserPasswordInput!) {
                  setUserPassword(input: $input)
                }
                "#,
                json!({
                    "input": {
                        "userId": user_id,
                        "newPassword": new_password,
                    }
                }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Identity);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        Ok(data
            .get("setUserPassword")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    #[wasm_bindgen(js_name = revokeUserSessions)]
    pub async fn revoke_user_sessions(&mut self, user_id: String) -> Result<i32, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation RevokeUserSessions($userId: String!) {
                  revokeUserSessions(userId: $userId)
                }
                "#,
                json!({ "userId": user_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Sessions);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        Ok(data
            .get("revokeUserSessions")
            .and_then(Value::as_i64)
            .unwrap_or_default() as i32)
    }

    #[wasm_bindgen(js_name = rotateJwtSigningKey)]
    pub async fn rotate_jwt_signing_key(&mut self) -> Result<bool, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation RotateJwtSigningKey {
                  rotateJwtSigningKey
                }
                "#,
                json!({}),
                Some(self.current_access_token()?),
            )
            .await?;
        self.refresh_browser_session(None, None).await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        Ok(data
            .get("rotateJwtSigningKey")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    #[wasm_bindgen(js_name = addLibraryRoot)]
    pub async fn add_library_root(
        &mut self,
        name: String,
        path: String,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                ADD_LIBRARY_ROOT_MUTATION,
                json!({ "input": { "name": name, "path": path } }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Artifacts);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = scanLibraryRoot)]
    pub async fn scan_library_root(&mut self, root_id: String) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                SCAN_LIBRARY_ROOT_MUTATION,
                json!({ "rootId": root_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Artifacts);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = updateMovieMetadata)]
    pub async fn update_movie_metadata(
        &mut self,
        movie_id: String,
        input: JsValue,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                UPDATE_MOVIE_METADATA_MUTATION,
                json!({ "movieId": movie_id, "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Artifacts);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = updateSeriesMetadata)]
    pub async fn update_series_metadata(
        &mut self,
        series_id: String,
        input: JsValue,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                UPDATE_SERIES_METADATA_MUTATION,
                json!({ "seriesId": series_id, "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Artifacts);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = updateSeasonMetadata)]
    pub async fn update_season_metadata(
        &mut self,
        season_id: String,
        input: JsValue,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                UPDATE_SEASON_METADATA_MUTATION,
                json!({ "seasonId": season_id, "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::LibraryRoots);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = updateEpisodeMetadata)]
    pub async fn update_episode_metadata(
        &mut self,
        episode_id: String,
        input: JsValue,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                UPDATE_EPISODE_METADATA_MUTATION,
                json!({ "episodeId": episode_id, "input": js_to_json(input)? }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::LibraryRoots);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = probePendingLibrarySources)]
    pub async fn probe_pending_library_sources(
        &mut self,
        limit: Option<u32>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation ProbePendingLibrarySources($limit: Int) {
                  probePendingLibrarySources(limit: $limit) {
                    attemptedSources
                    succeededSources
                    failedSources
                    lastProbedSourceId
                  }
                }
                "#,
                json!({ "limit": limit }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::LibraryRoots);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = resolvePendingLibraryMetadata)]
    pub async fn resolve_pending_library_metadata(
        &mut self,
        limit: Option<u32>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                r#"
                mutation ResolvePendingLibraryMetadata($limit: Int) {
                  resolvePendingLibraryMetadata(limit: $limit) {
                    attemptedCandidates
                    resolvedMovies
                    resolvedEpisodes
                    failedCandidates
                    lastCandidateId
                  }
                }
                "#,
                json!({ "limit": limit }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::LibraryRoots);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = derivePendingSubtitleArtifacts)]
    pub async fn derive_pending_subtitle_artifacts(
        &mut self,
        limit: Option<u32>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION,
                json!({ "limit": limit }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::LibraryRoots);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = derivePendingSeekArtifacts)]
    pub async fn derive_pending_seek_artifacts(
        &mut self,
        limit: Option<u32>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION,
                json!({ "limit": limit }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Artifacts);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = derivePendingTrickplayArtifacts)]
    pub async fn derive_pending_trickplay_artifacts(
        &mut self,
        limit: Option<u32>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                DERIVE_PENDING_TRICKPLAY_ARTIFACTS_MUTATION,
                json!({ "limit": limit }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Artifacts);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Library);
        self.runtime
            .borrow_mut()
            .invalidate(InvalidationScope::Audit);
        self.emit(RuntimeEventKind::DataInvalidated);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = loadSeekArtifactCounts)]
    pub async fn load_seek_artifact_counts(
        &mut self,
        root_id: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let data = self
            .graphql(
                LOAD_SEEK_ARTIFACT_COUNTS_QUERY,
                json!({ "rootId": root_id }),
                Some(self.current_access_token()?),
            )
            .await?;
        self.runtime
            .borrow_mut()
            .clear_scope(InvalidationScope::Artifacts);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        to_js_value(&data)
    }

    #[wasm_bindgen(js_name = setPlayerShellUnavailable)]
    pub fn set_player_shell_unavailable(&self) {
        self.runtime.borrow_mut().set_player_shell_unavailable();
        self.emit(RuntimeEventKind::PlayerShellChanged);
    }

    #[wasm_bindgen(js_name = setPlayerShellIdle)]
    pub fn set_player_shell_idle(&self) {
        self.runtime.borrow_mut().set_player_shell_idle();
        self.emit(RuntimeEventKind::PlayerShellChanged);
    }

    #[wasm_bindgen(js_name = dispose)]
    pub fn dispose(&mut self) -> Result<(), JsValue> {
        self.clear_autoplay_next_timer();
        self.stop_admin_events()
    }
}

impl VoltRuntime {
    fn adopt_client_authorization(&self, data: &Value) -> Result<JsValue, JsValue> {
        let mut request = ClientAuthorizationRequest::from_graphql_data(data)
            .ok_or_else(|| js_error("client authorization payload was invalid"))?;
        // Browsers rely on the HttpOnly `volt_client` cookie the server sets
        // alongside an issued token; keep the token itself out of JS.
        request.client_token = None;
        let next_poll_delay_ms = self
            .authorization_poll
            .borrow_mut()
            .next_delay(Some(request.poll_after_seconds))
            .as_millis() as u64;
        let mut value = serde_json::to_value(&request).map_err(js_error_from)?;
        value["nextPollDelayMs"] = json!(next_poll_delay_ms);
        to_js_value(&value)
    }

    async fn load_roster(&self) -> Result<AccountRoster, JsValue> {
        Ok(storage_get(&self.storage, STORAGE_ACCOUNT_ROSTER_KEY)
            .await?
            .map(|raw| AccountRoster::from_json_str(&raw))
            .unwrap_or_else(AccountRoster::new))
    }

    async fn save_roster(&self, roster: &AccountRoster) -> Result<(), JsValue> {
        storage_set(
            &self.storage,
            STORAGE_ACCOUNT_ROSTER_KEY,
            &roster.to_json().to_string(),
        )
        .await
    }

    fn emit(&self, kind: RuntimeEventKind) {
        if matches!(kind, RuntimeEventKind::PlaybackControllerChanged) {
            emit_playback_controller_event(
                &self.runtime,
                self.listeners.as_ref(),
                &self.playback_controller,
            );
            return;
        }
        let payload = json!({
            "kind": kind,
            "authSnapshot": self.runtime.borrow().auth_snapshot(),
            "connectionSnapshot": self.runtime.borrow().connection_snapshot(),
            "playerShellSnapshot": self.runtime.borrow().player_shell_snapshot(),
            "playbackControllerSnapshot": self.playback_controller.borrow().snapshot,
        });
        if let Ok(value) = to_value(&payload) {
            notify_listeners(self.listeners.as_ref(), &value);
        }
    }

    fn apply_browser_session(&self, payload: BrowserSessionState) {
        self.runtime.borrow_mut().apply_browser_session(payload);
        self.emit(RuntimeEventKind::AuthChanged);
        self.emit(RuntimeEventKind::ConnectionStateChanged);
        self.emit(RuntimeEventKind::PlayerShellChanged);
    }

    fn reset_playback_controller(&self) {
        self.clear_autoplay_next_timer();
        let playback_rate = self.playback_controller.borrow().snapshot.playback_rate;
        let autoplay_next_enabled = self
            .playback_controller
            .borrow()
            .snapshot
            .autoplay_next_enabled;
        let snapshot = PlaybackControllerSnapshot {
            playback_rate,
            autoplay_next_enabled,
            ..PlaybackControllerSnapshot::default()
        };
        self.playback_controller.borrow_mut().snapshot = snapshot;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
    }

    fn start_playback_profile_probe(&self) -> Result<JsFuture, JsValue> {
        start_js_async_method(&self.browser, "detectPlaybackProfile", &JsValue::UNDEFINED)
    }

    /// A smaller profile to ask again with when Auto would convert beyond the screen's size.
    fn conversion_profile(&self, profile: &Value, decision: &Value, quality: &str) -> Option<Value> {
        let decision = PlaybackDecisionSnapshot::graphql_value(decision).ok()?;
        // Hosts without this method have no screen to measure.
        let limits = call_js_method(
            &self.browser, "conversionVideoLimits", &JsValue::UNDEFINED, &JsValue::UNDEFINED,
        ).ok()?;
        playback_quality::profile_for_conversion(profile, &js_to_json(limits).ok()?, decision, quality)
    }

    async fn stored_playback_rate(&self) -> Result<f64, JsValue> {
        Ok(storage_get(&self.storage, STORAGE_PLAYBACK_RATE_KEY)
            .await?
            .and_then(|value| value.parse::<f64>().ok())
            .map(normalize_playback_rate)
            .unwrap_or(DEFAULT_PLAYBACK_RATE))
    }

    async fn stored_autoplay_next_enabled(&self) -> Result<bool, JsValue> {
        Ok(storage_get(&self.storage, STORAGE_AUTOPLAY_NEXT_KEY)
            .await?
            .as_deref()
            .map(|value| value == "true")
            .unwrap_or(DEFAULT_AUTOPLAY_NEXT_ENABLED))
    }

    fn clear_autoplay_next_timer(&self) {
        clear_interval_handle(self.autoplay_next_interval_handle.as_ref());
        *self.autoplay_next_interval_callback.borrow_mut() = None;
    }

    fn schedule_autoplay_next_timer(&self) -> Result<(), JsValue> {
        if self.autoplay_next_interval_handle.get().is_some() {
            return Ok(());
        }
        if self
            .playback_controller
            .borrow()
            .next_up_countdown_deadline_ms
            .is_none()
        {
            return Ok(());
        }

        let runtime = self.runtime.clone();
        let listeners = self.listeners.clone();
        let playback_controller = self.playback_controller.clone();
        let handle = self.autoplay_next_interval_handle.clone();
        let callback = Closure::wrap(Box::new(move || {
            let mut controller = playback_controller.borrow_mut();
            let Some(deadline_ms) = controller.next_up_countdown_deadline_ms else {
                clear_interval_handle(handle.as_ref());
                return;
            };
            let remaining_ms = autoplay_next_deadline_remaining_ms(deadline_ms);
            controller.snapshot.next_up_countdown_ms = Some(remaining_ms);
            if remaining_ms == 0 {
                controller.next_up_countdown_deadline_ms = None;
                clear_interval_handle(handle.as_ref());
            }
            drop(controller);
            emit_playback_controller_event(&runtime, listeners.as_ref(), &playback_controller);
        }) as Box<dyn FnMut()>);

        let global = js_sys::global();
        let set_interval = Reflect::get(&global, &JsValue::from_str("setInterval"))?
            .dyn_into::<Function>()
            .map_err(|_| js_error("setInterval is unavailable"))?;
        let interval_id = set_interval
            .call2(
                &JsValue::NULL,
                callback.as_ref().unchecked_ref(),
                &JsValue::from_f64(NEXT_UP_COUNTDOWN_TICK_MS as f64),
            )?
            .as_f64()
            .ok_or_else(|| js_error("setInterval did not return a numeric handle"))?
            as i32;
        self.autoplay_next_interval_handle.set(Some(interval_id));
        *self.autoplay_next_interval_callback.borrow_mut() = Some(callback);
        Ok(())
    }

    fn replace_queued_next(
        &self,
        queued: Option<(String, Option<Value>)>,
    ) -> Result<JsValue, JsValue> {
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.queued_next = queued;
            controller.refresh_next_up_entry();
        }
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    fn reconcile_next_up_overlay_state(&self) -> Result<(), JsValue> {
        let now_ms = js_sys::Date::now().max(0.0) as u64;
        let (clear_timer, ensure_timer) = {
            let mut controller = self.playback_controller.borrow_mut();
            let visible_window = next_up_visible_for_position(&controller.snapshot);
            if !visible_window {
                controller.snapshot.next_up_visible = false;
                controller.snapshot.next_up_countdown_ms = None;
                controller.snapshot.autoplay_next_canceled = false;
                controller.next_up_post_end = false;
                controller.next_up_countdown_deadline_ms = None;
                (true, false)
            } else {
                controller.snapshot.next_up_visible = true;
                if controller.next_up_post_end
                    && controller.snapshot.autoplay_next_enabled
                    && !controller.snapshot.autoplay_next_canceled
                {
                    if controller.next_up_countdown_deadline_ms.is_none() {
                        controller.next_up_countdown_deadline_ms =
                            Some(now_ms.saturating_add(NEXT_UP_COUNTDOWN_MS));
                    }
                    controller.snapshot.next_up_countdown_ms = controller
                        .next_up_countdown_deadline_ms
                        .map(autoplay_next_deadline_remaining_ms);
                    (false, controller.next_up_countdown_deadline_ms.is_some())
                } else {
                    controller.snapshot.next_up_countdown_ms = None;
                    controller.next_up_countdown_deadline_ms = None;
                    (true, false)
                }
            }
        };

        if clear_timer {
            self.clear_autoplay_next_timer();
        }
        if ensure_timer {
            self.schedule_autoplay_next_timer()?;
        }
        Ok(())
    }

    fn bound_position_ms(&self, position_ms: u64) -> u64 {
        let runtime_ms = self
            .playback_controller
            .borrow()
            .snapshot
            .logical_runtime_ms;
        runtime_ms
            .map(|runtime_ms| position_ms.min(runtime_ms))
            .unwrap_or(position_ms)
    }

    fn controller_playback_session_id(&self) -> Option<String> {
        self.playback_controller
            .borrow()
            .snapshot
            .playback
            .as_ref()
            .and_then(|playback| json_string_at(playback, "/session/id"))
    }

    fn subtitle_track_change_requires_restart(
        &self,
        current_track_index: Option<u32>,
        next_track_index: Option<u32>,
    ) -> bool {
        let Some(playback) = self.playback_controller.borrow().snapshot.playback.clone() else {
            return false;
        };
        let current_requires_restart =
            subtitle_track_switch_requires_restart(&playback, current_track_index);
        let next_requires_restart =
            subtitle_track_switch_requires_restart(&playback, next_track_index);
        current_requires_restart || next_requires_restart
    }

    fn audio_track_change_requires_restart(&self) -> bool {
        self.playback_controller
            .borrow()
            .snapshot
            .playback
            .as_ref()
            .and_then(|playback| json_string_at(playback, "/audioTrackSwitchPolicy"))
            .map(|policy| policy != "SEAMLESS")
            .unwrap_or(true)
    }

    async fn restart_playback_with_tracks(
        &mut self,
        selected_audio_track_index: Option<u32>,
        selected_subtitle_track_index: Option<u32>,
    ) -> Result<JsValue, JsValue> {
        self.restart_playback_with_quality(
            selected_audio_track_index,
            selected_subtitle_track_index,
            None,
            None,
        )
        .await
    }

    async fn restart_playback_with_quality(
        &mut self,
        selected_audio_track_index: Option<u32>,
        selected_subtitle_track_index: Option<u32>,
        requested_quality: Option<String>,
        resume_position_ms: Option<u64>,
    ) -> Result<JsValue, JsValue> {
        let Some(playable) = self.playback_controller.borrow().snapshot.playable.clone() else {
            return self.playback_controller_snapshot();
        };
        let Some(playback) = self.playback_controller.borrow().snapshot.playback.clone() else {
            return self.playback_controller_snapshot();
        };
        let (quality, was_paused) = {
            let controller = self.playback_controller.borrow();
            (
                requested_quality.unwrap_or_else(|| controller.snapshot.quality_preference.clone()),
                resume_position_ms.is_none() && controller.snapshot.paused,
            )
        };
        let profile = js_to_json(self.start_playback_profile_probe()?.await?)?;
        let playback_profile = playback_quality::profile_for_quality(profile, &quality)
            .map_err(js_error)?;
        let logical_position_ms = resume_position_ms.unwrap_or_else(|| {
            self.playback_controller
                .borrow()
                .snapshot
                .logical_position_ms
        });
        let media_id = json_string_at(&playable, "/mediaId")
            .ok_or_else(|| js_error("playable is missing mediaId"))?;
        let session_id = json_string_at(&playback, "/session/id")
            .ok_or_else(|| js_error("playback session is missing id"))?;
        let mut decision_input = json!({
            "mediaId": media_id,
            // Another version can have other tracks and another cut, so stay on this one.
            "mediaSourceId": json_string_at(&playback, "/session/mediaSourceId"),
            "playbackProfile": playback_profile.clone(),
            "selectedAudioTrackIndex": selected_audio_track_index,
            "selectedSubtitleTrackIndex": selected_subtitle_track_index,
        });
        let mut decision_envelope =
            js_to_json(self.playback_decision(to_js_value(&decision_input)?).await?)?;
        if let Some(reduced) = self.conversion_profile(&playback_profile, &decision_envelope, &quality) {
            decision_input["playbackProfile"] = reduced;
            decision_envelope =
                js_to_json(self.playback_decision(to_js_value(&decision_input)?).await?)?;
        }
        let decision_snapshot = PlaybackDecisionSnapshot::from_graphql_data(&decision_envelope)
            .map_err(|error| js_error(error.to_string()))?;
        let decision = PlaybackDecisionSnapshot::graphql_value(&decision_envelope)
            .map_err(|error| js_error(error.to_string()))?
            .clone();
        playback_quality::validate_decision(&decision, &quality).map_err(js_error)?;
        let playback_envelope = js_to_json(
            self.start_playback(to_js_value(&json!({
                "decisionId": decision_snapshot.id,
                "startPositionMs": logical_position_ms,
            }))?)
            .await?,
        )?;
        PlaybackControlPayloadSnapshot::from_start_graphql_data(&playback_envelope)
            .map_err(|error| js_error(error.to_string()))?;
        let next_playback = PlaybackControlPayloadSnapshot::start_graphql_value(&playback_envelope)
            .map_err(|error| js_error(error.to_string()))?
            .clone();
        // Keep the old stream alive if negotiation or replacement startup fails.
        let _ = self
            .end_playback_session(to_js_value(&json!({
                "playbackSessionId": session_id,
                "positionMs": logical_position_ms,
            }))?)
            .await;
        let desired_media_time_ms =
            playback_desired_media_time_ms(&next_playback, logical_position_ms);
        let pending_client_offset_ms = playback_pending_client_offset_ms(&next_playback);
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.decision = Some(decision);
            controller.snapshot.playback = Some(next_playback.clone());
            controller.snapshot.attach_strategy =
                Some(playback_attach_strategy(&playback_profile, &next_playback));
            controller.snapshot.phase = PlaybackControllerPhase::Recovering;
            controller.snapshot.paused = was_paused;
            controller.snapshot.quality_preference = quality;
            controller.snapshot.logical_position_ms =
                playback_requested_position_ms(&next_playback).unwrap_or(logical_position_ms);
            controller.snapshot.logical_runtime_ms =
                playback_runtime_ms(&next_playback).or(controller.snapshot.logical_runtime_ms);
            controller.snapshot.scrub_preview_position_ms = None;
            controller.snapshot.pending_direct_seek_position_ms = None;
            controller.snapshot.buffered_ranges.clear();
            controller.snapshot.selected_audio_track_index = selected_audio_track_index;
            controller.snapshot.selected_subtitle_track_index = selected_subtitle_track_index;
            controller.snapshot.current_chapter_index = chapter_index_for_position_value(
                playable_chapters(controller.snapshot.playable.as_ref()),
                controller.snapshot.logical_position_ms,
            );
            controller.snapshot.error = None;
            controller.snapshot.seek_alignment = json_string_at(&next_playback, "/seekAlignment");
            controller.snapshot.playback_action_required = false;
            controller.snapshot.desired_media_time_ms = desired_media_time_ms;
            controller.snapshot.pending_client_offset_ms = pending_client_offset_ms;
            controller.next_up_post_end = false;
            controller.next_up_countdown_deadline_ms = None;
            controller.advance_playback_mount_cycle();
        }
        self.reconcile_next_up_overlay_state()?;
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        self.playback_controller_snapshot()
    }

    async fn stop_current_playback(&mut self) -> Result<(), JsValue> {
        self.clear_autoplay_next_timer();
        let session_id = self.controller_playback_session_id();
        let playable_ref = self
            .playback_controller
            .borrow()
            .snapshot
            .playable
            .as_ref()
            .and_then(|playable| json_string_at(playable, "/playableRef"));
        let logical_position_ms = self
            .playback_controller
            .borrow()
            .snapshot
            .logical_position_ms;
        if let Some(session_id) = session_id {
            let _ = self
                .end_playback_session(to_js_value(&json!({
                    "playbackSessionId": session_id,
                    "positionMs": logical_position_ms,
                }))?)
                .await;
        }
        let updated_playable = if let Some(playable_ref) = playable_ref {
            let playable_envelope = js_to_json(self.load_playable_for_watch(playable_ref).await?)?;
            PlayableForWatchSnapshot::graphql_value(&playable_envelope)
                .ok()
                .cloned()
        } else {
            None
        };
        {
            let mut controller = self.playback_controller.borrow_mut();
            controller.snapshot.playable = updated_playable
                .clone()
                .or(controller.snapshot.playable.clone());
            controller.snapshot.playback = None;
            controller.snapshot.attach_strategy = None;
            controller.snapshot.phase = PlaybackControllerPhase::Stopped;
            controller.snapshot.paused = true;
            controller.snapshot.logical_position_ms = playable_bookmark_position_ms(
                controller
                    .snapshot
                    .playable
                    .as_ref()
                    .unwrap_or(&Value::Null),
            )
            .unwrap_or(logical_position_ms);
            controller.snapshot.logical_runtime_ms = updated_playable
                .as_ref()
                .and_then(playable_runtime_ms)
                .or(controller.snapshot.logical_runtime_ms);
            controller.snapshot.scrub_preview_position_ms = None;
            controller.snapshot.pending_direct_seek_position_ms = None;
            controller.snapshot.buffered_ranges.clear();
            controller.snapshot.current_chapter_index = chapter_index_for_position_value(
                playable_chapters(controller.snapshot.playable.as_ref()),
                controller.snapshot.logical_position_ms,
            );
            controller.snapshot.error = None;
            controller.snapshot.playback_action_required = false;
            controller.refresh_next_up_entry();
            controller.snapshot.autoplay_next_canceled = false;
            controller.snapshot.next_up_visible = false;
            controller.snapshot.next_up_countdown_ms = None;
            controller.snapshot.seek_alignment = None;
            controller.snapshot.desired_media_time_ms = None;
            controller.snapshot.pending_client_offset_ms = None;
            controller.next_up_post_end = false;
            controller.next_up_countdown_deadline_ms = None;
            controller.advance_playback_mount_cycle();
        }
        self.emit(RuntimeEventKind::PlaybackControllerChanged);
        Ok(())
    }

    fn current_access_token(&self) -> Result<String, JsValue> {
        self.runtime
            .borrow()
            .auth_snapshot()
            .access_token
            .ok_or_else(|| js_error("browser session is not authenticated"))
    }

    async fn graphql(
        &self,
        query: &str,
        variables: Value,
        access_token: Option<String>,
    ) -> Result<Value, JsValue> {
        let mut request = graphql_request_payload(query, variables, access_token);
        if let Some(client_token) = self.client_token.borrow().clone() {
            request["client_token"] = json!(client_token);
        }
        let envelope: GraphqlEnvelope = loop {
            let result =
                call_js_async_method(&self.transport, "execute", &to_js_value(&request)?).await?;
            let envelope: GraphqlEnvelope = from_value(result)?;
            if query == LOAD_WEB_PLAYER_LIBRARY_QUERY
                && request["query"] != LOAD_PLAYER_LIBRARY_QUERY
                && envelope.data.is_none()
                && let Some(errors) = &envelope.errors
            {
                // Installed viewer clients also connect to servers with earlier library schemas.
                if errors.iter().any(|error| error.message.starts_with("Unknown field")
                    && error.message.contains("externalVideos"))
                {
                    request["query"] = json!(LOAD_PLAYER_LIBRARY_QUERY);
                    continue;
                }
                if request["query"] == LOAD_WEB_PLAYER_LIBRARY_QUERY
                    && errors.iter().any(|error| error.message.starts_with("Unknown field")
                        && error.message.contains("collectionType"))
                {
                    request["query"] = json!(LOAD_WEB_PLAYER_LIBRARY_LEGACY_QUERY);
                    continue;
                }
            }
            break envelope;
        };
        if let Some(errors) = envelope.errors
            && !errors.is_empty()
        {
            if let Some(error) = errors
                .iter()
                .find(|error| graphql_error_code(error) == Some(CLIENT_NOT_AUTHORIZED_CODE))
            {
                // The install lost (or never had) authorisation: user sessions
                // are meaningless until it is approved again.
                self.stop_admin_events()?;
                self.runtime.borrow_mut().clear_auth();
                self.reset_playback_controller();
                self.runtime.borrow_mut().mark_error(error.message.clone());
                self.emit(RuntimeEventKind::AuthChanged);
                self.emit(RuntimeEventKind::ConnectionStateChanged);
                self.emit(RuntimeEventKind::PlayerShellChanged);
                return Err(js_coded_error(
                    error.message.clone(),
                    CLIENT_NOT_AUTHORIZED_CODE,
                ));
            }
            // An older server that lacks a feature is still connected; the page
            // that asked decides what to show without it.
            if errors
                .iter()
                .all(|error| error.message.starts_with("Unknown field"))
            {
                return Err(js_error(errors[0].message.clone()));
            }
            if let Some(error) = errors.iter().find(|error| {
                matches!(
                    graphql_error_code(error),
                    Some(
                        "ACCOUNT_CREATION_DISABLED"
                            | "INVALID_USERNAME"
                            | "USERNAME_TAKEN"
                            | "PASSWORD_TOO_SHORT"
                            | "PASSWORD_TOO_COMMON"
                            | "CLIENT_STATE_CONFLICT"
                    )
                )
            }) {
                let code = graphql_error_code(error).unwrap_or_default().to_string();
                return Err(js_coded_error(error.message.clone(), &code));
            }
            if errors
                .iter()
                .any(|error| matches!(graphql_error_code(error), Some("UNAUTHENTICATED")))
            {
                self.stop_admin_events()?;
                storage_remove(&self.storage, STORAGE_SESSION_HINT_KEY).await?;
                self.runtime.borrow_mut().clear_auth();
                self.reset_playback_controller();
                self.runtime
                    .borrow_mut()
                    .mark_error(errors[0].message.clone());
                self.emit(RuntimeEventKind::AuthChanged);
                self.emit(RuntimeEventKind::ConnectionStateChanged);
                self.emit(RuntimeEventKind::PlayerShellChanged);
            } else {
                self.runtime
                    .borrow_mut()
                    .mark_error(errors[0].message.clone());
                self.emit(RuntimeEventKind::ConnectionStateChanged);
            }
            return Err(js_error(errors[0].message.clone()));
        }

        envelope
            .data
            .ok_or_else(|| js_error("GraphQL response did not include data"))
    }

    async fn start_admin_events(&mut self) -> Result<(), JsValue> {
        self.stop_admin_events()?;
        let catch_up_after_sequence = self.projection.borrow().latest_sequence().unwrap_or(0);
        let access_token = self.current_access_token()?;
        let runtime = self.runtime.clone();
        let projection = self.projection.clone();
        let listeners = self.listeners.clone();
        let playback_controller = self.playback_controller.clone();
        let callback = Closure::wrap(Box::new(move |event: JsValue| {
            let Ok(event) = from_value::<EventEnvelopeSnapshot>(event) else {
                return;
            };
            let Ok(event) = event.try_into() else {
                return;
            };
            let scopes = projection
                .borrow_mut()
                .apply_to_runtime(event, &mut runtime.borrow_mut());
            if !scopes.is_empty() {
                let runtime = runtime.borrow();
                let payload = json!({
                    "kind": RuntimeEventKind::DataInvalidated,
                    "changedScopes": scopes,
                    "authSnapshot": runtime.auth_snapshot(),
                    "connectionSnapshot": runtime.connection_snapshot(),
                    "playerShellSnapshot": runtime.player_shell_snapshot(),
                    "playbackControllerSnapshot": playback_controller.borrow().snapshot,
                });
                if let Ok(value) = to_value(&payload) {
                    notify_listeners(listeners.as_ref(), &value);
                }
            }
        }) as Box<dyn FnMut(JsValue)>);

        let disposer = call_js_method(
            &self.transport,
            "subscribeEvents",
            &to_js_value(&json!({
                "accessToken": access_token,
                "clientToken": self.client_token.borrow().clone(),
                "query": ADMIN_EVENTS_SUBSCRIPTION,
            }))?,
            callback.as_ref(),
        )?;
        *self.subscription_disposer.borrow_mut() = Some(disposer.dyn_into::<Function>()?);
        *self.subscription_callback.borrow_mut() = Some(callback);
        if let Err(error) = self
            .load_event_history_after(catch_up_after_sequence, Value::Null)
            .await
        {
            let _ = self.stop_admin_events();
            return Err(error);
        }
        Ok(())
    }

    async fn start_client_invalidations(&mut self) -> Result<(), JsValue> {
        self.stop_admin_events()?;
        let catch_up_after_sequence = self.projection.borrow().latest_sequence().unwrap_or(0);
        let access_token = self.current_access_token()?;
        let runtime = self.runtime.clone();
        let projection = self.projection.clone();
        let listeners = self.listeners.clone();
        let playback_controller = self.playback_controller.clone();
        let callback = Closure::wrap(Box::new(move |invalidation: JsValue| {
            let Ok(invalidation) = from_value::<ClientInvalidationSnapshot>(invalidation) else {
                return;
            };
            let scopes = projection
                .borrow_mut()
                .apply_client_invalidation_to_runtime(invalidation, &mut runtime.borrow_mut());
            if !scopes.is_empty() {
                let runtime = runtime.borrow();
                let payload = json!({
                    "kind": RuntimeEventKind::DataInvalidated,
                    "changedScopes": scopes,
                    "authSnapshot": runtime.auth_snapshot(),
                    "connectionSnapshot": runtime.connection_snapshot(),
                    "playerShellSnapshot": runtime.player_shell_snapshot(),
                    "playbackControllerSnapshot": playback_controller.borrow().snapshot,
                });
                if let Ok(value) = to_value(&payload) {
                    notify_listeners(listeners.as_ref(), &value);
                }
            }
        }) as Box<dyn FnMut(JsValue)>);

        let disposer = call_js_method(
            &self.transport,
            "subscribeClientInvalidations",
            &to_js_value(&json!({
                "accessToken": access_token,
                "clientToken": self.client_token.borrow().clone(),
                "query": CLIENT_INVALIDATIONS_SUBSCRIPTION,
            }))?,
            callback.as_ref(),
        )?;
        *self.subscription_disposer.borrow_mut() = Some(disposer.dyn_into::<Function>()?);
        *self.subscription_callback.borrow_mut() = Some(callback);
        if let Err(error) = self
            .load_client_invalidation_history_after(catch_up_after_sequence, Value::Null)
            .await
        {
            let _ = self.stop_admin_events();
            return Err(error);
        }
        Ok(())
    }

    async fn start_admin_events_if_allowed(&mut self) -> Result<(), JsValue> {
        let auth = self.runtime.borrow().auth_snapshot();
        let player_only = js_sys::Reflect::get(&self.transport, &JsValue::from_str("playerOnly"))
            .ok()
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let can_read_admin_events = auth
            .viewer
            .as_ref()
            .is_some_and(|viewer| matches!(viewer.profile.role, Role::Admin))
            || auth
                .access
                .global
                .contains(&GlobalEntitlement::OperationsRead);
        if can_read_admin_events && !player_only {
            self.start_admin_events().await
        } else {
            self.start_client_invalidations().await
        }
    }

    fn stop_admin_events(&self) -> Result<(), JsValue> {
        if let Some(disposer) = self.subscription_disposer.borrow_mut().take() {
            let _ = disposer.call0(&JsValue::NULL)?;
        }
        *self.subscription_callback.borrow_mut() = None;
        Ok(())
    }
}

fn graphql_request_payload(query: &str, variables: Value, access_token: Option<String>) -> Value {
    json!({
        "query": query,
        "variables": variables,
        "access_token": access_token,
    })
}

#[derive(Debug, Clone, Deserialize)]
struct GraphqlEnvelope {
    data: Option<Value>,
    errors: Option<Vec<GraphqlError>>,
}

#[derive(Debug, Clone, Deserialize)]
struct GraphqlError {
    message: String,
    #[serde(default)]
    extensions: GraphqlErrorExtensions,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct GraphqlErrorExtensions {
    code: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceRegistrationDto {
    client_device_id: String,
    name: String,
    platform: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrowserSessionPayloadDto {
    viewer: ViewerDto,
    access: ViewerAccessDto,
    session: SessionDto,
    access_token: String,
    access_token_expires_at_ms: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewerDto {
    id: String,
    username: String,
    display_name: String,
    disabled: bool,
    role: GraphqlRole,
    policy: UserPolicyDto,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthenticatedViewerDto {
    id: String,
    username: String,
    display_name: String,
    disabled: bool,
    role: GraphqlRole,
    policy: UserPolicyDto,
    access: ViewerAccessDto,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionAuthenticationPayloadDto {
    viewer: AuthenticatedViewerDto,
    session: SessionDto,
    access_token: String,
    access_token_expires_at_ms: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserPolicyDto {
    remote_access_allowed: bool,
    playback_allowed: bool,
    download_allowed: bool,
    transcoding_allowed: bool,
    max_active_sessions: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewerAccessDto {
    global: Vec<GraphqlGlobalEntitlement>,
    libraries: Vec<LibraryAccessDto>,
    devices: Vec<DeviceAccessDto>,
    sessions: Vec<SessionAccessDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LibraryAccessDto {
    library_id: String,
    actions: Vec<GraphqlLibraryAction>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceAccessDto {
    device_id: String,
    actions: Vec<GraphqlDeviceAction>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionAccessDto {
    session_id: String,
    actions: Vec<GraphqlSessionAction>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionDto {
    id: String,
    user_id: String,
    device_id: String,
    authentication: GraphqlAuthenticationMethod,
    last_seen_at_ms: String,
    revoked: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum GraphqlRole {
    Anonymous,
    User,
    Operator,
    Admin,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum GraphqlAuthenticationMethod {
    LocalPassword,
    RefreshToken,
    SessionToken,
    System,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum GraphqlGlobalEntitlement {
    UsersRead,
    UsersManage,
    ApiKeysManage,
    LibraryAdmin,
    CollectionsManageAny,
    SessionsViewAny,
    SessionsControlAny,
    PlaybackControlAny,
    DevicesViewAny,
    DevicesManageAny,
    NotificationsManageAny,
    MetadataManageAny,
    ArtworkManageAny,
    SubtitlesManageAny,
    LyricsManageAny,
    TrickplayManageAny,
    PluginsManage,
    OperationsRead,
    OperationsManage,
    BackupsManage,
    ServerLifecycleManage,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum GraphqlLibraryAction {
    Browse,
    Play,
    Download,
    MetadataManage,
    DeleteContent,
    Manage,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum GraphqlDeviceAction {
    Use,
    Manage,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum GraphqlSessionAction {
    View,
    Control,
}

impl TryFrom<BrowserSessionPayloadDto> for BrowserSessionState {
    type Error = JsValue;

    fn try_from(value: BrowserSessionPayloadDto) -> Result<Self, Self::Error> {
        browser_session_state(
            UserIdentityParts {
                id: value.viewer.id,
                username: value.viewer.username,
                display_name: value.viewer.display_name,
                disabled: value.viewer.disabled,
                role: value.viewer.role,
                policy: value.viewer.policy,
            },
            value.access,
            value.session,
            value.access_token,
            value.access_token_expires_at_ms,
        )
    }
}

impl TryFrom<SessionAuthenticationPayloadDto> for BrowserSessionState {
    type Error = JsValue;

    fn try_from(value: SessionAuthenticationPayloadDto) -> Result<Self, Self::Error> {
        browser_session_state(
            UserIdentityParts {
                id: value.viewer.id,
                username: value.viewer.username,
                display_name: value.viewer.display_name,
                disabled: value.viewer.disabled,
                role: value.viewer.role,
                policy: value.viewer.policy,
            },
            value.viewer.access,
            value.session,
            value.access_token,
            value.access_token_expires_at_ms,
        )
    }
}

impl From<GraphqlRole> for Role {
    fn from(value: GraphqlRole) -> Self {
        match value {
            GraphqlRole::Anonymous => Self::Anonymous,
            GraphqlRole::User => Self::User,
            GraphqlRole::Operator => Self::Operator,
            GraphqlRole::Admin => Self::Admin,
        }
    }
}

impl From<GraphqlAuthenticationMethod> for AuthenticationMethod {
    fn from(value: GraphqlAuthenticationMethod) -> Self {
        match value {
            GraphqlAuthenticationMethod::LocalPassword => Self::LocalPassword,
            GraphqlAuthenticationMethod::RefreshToken => Self::RefreshToken,
            GraphqlAuthenticationMethod::SessionToken => Self::SessionToken,
            GraphqlAuthenticationMethod::System => Self::System,
        }
    }
}

impl From<GraphqlGlobalEntitlement> for GlobalEntitlement {
    fn from(value: GraphqlGlobalEntitlement) -> Self {
        match value {
            GraphqlGlobalEntitlement::UsersRead => Self::UsersRead,
            GraphqlGlobalEntitlement::UsersManage => Self::UsersManage,
            GraphqlGlobalEntitlement::ApiKeysManage => Self::ApiKeysManage,
            GraphqlGlobalEntitlement::LibraryAdmin => Self::LibraryAdmin,
            GraphqlGlobalEntitlement::CollectionsManageAny => Self::CollectionsManageAny,
            GraphqlGlobalEntitlement::SessionsViewAny => Self::SessionsViewAny,
            GraphqlGlobalEntitlement::SessionsControlAny => Self::SessionsControlAny,
            GraphqlGlobalEntitlement::PlaybackControlAny => Self::PlaybackControlAny,
            GraphqlGlobalEntitlement::DevicesViewAny => Self::DevicesViewAny,
            GraphqlGlobalEntitlement::DevicesManageAny => Self::DevicesManageAny,
            GraphqlGlobalEntitlement::NotificationsManageAny => Self::NotificationsManageAny,
            GraphqlGlobalEntitlement::MetadataManageAny => Self::MetadataManageAny,
            GraphqlGlobalEntitlement::ArtworkManageAny => Self::ArtworkManageAny,
            GraphqlGlobalEntitlement::SubtitlesManageAny => Self::SubtitlesManageAny,
            GraphqlGlobalEntitlement::LyricsManageAny => Self::LyricsManageAny,
            GraphqlGlobalEntitlement::TrickplayManageAny => Self::TrickplayManageAny,
            GraphqlGlobalEntitlement::PluginsManage => Self::PluginsManage,
            GraphqlGlobalEntitlement::OperationsRead => Self::OperationsRead,
            GraphqlGlobalEntitlement::OperationsManage => Self::OperationsManage,
            GraphqlGlobalEntitlement::BackupsManage => Self::BackupsManage,
            GraphqlGlobalEntitlement::ServerLifecycleManage => Self::ServerLifecycleManage,
        }
    }
}

impl From<GraphqlLibraryAction> for LibraryAction {
    fn from(value: GraphqlLibraryAction) -> Self {
        match value {
            GraphqlLibraryAction::Browse => Self::Browse,
            GraphqlLibraryAction::Play => Self::Play,
            GraphqlLibraryAction::Download => Self::Download,
            GraphqlLibraryAction::MetadataManage => Self::MetadataManage,
            GraphqlLibraryAction::DeleteContent => Self::DeleteContent,
            GraphqlLibraryAction::Manage => Self::Manage,
        }
    }
}

impl From<GraphqlDeviceAction> for DeviceAction {
    fn from(value: GraphqlDeviceAction) -> Self {
        match value {
            GraphqlDeviceAction::Use => Self::Use,
            GraphqlDeviceAction::Manage => Self::Manage,
        }
    }
}

impl From<GraphqlSessionAction> for SessionAction {
    fn from(value: GraphqlSessionAction) -> Self {
        match value {
            GraphqlSessionAction::View => Self::View,
            GraphqlSessionAction::Control => Self::Control,
        }
    }
}

async fn call_js_async_method(
    target: &JsValue,
    method_name: &str,
    arg: &JsValue,
) -> Result<JsValue, JsValue> {
    start_js_async_method(target, method_name, arg)?.await
}

fn start_js_async_method(
    target: &JsValue,
    method_name: &str,
    arg: &JsValue,
) -> Result<JsFuture, JsValue> {
    let promise =
        call_js_method(target, method_name, arg, &JsValue::UNDEFINED)?.dyn_into::<Promise>()?;
    Ok(JsFuture::from(promise))
}

fn call_js_method(
    target: &JsValue,
    method_name: &str,
    first_arg: &JsValue,
    second_arg: &JsValue,
) -> Result<JsValue, JsValue> {
    let method = Reflect::get(target, &JsValue::from_str(method_name))?.dyn_into::<Function>()?;
    if second_arg.is_undefined() {
        method.call1(target, first_arg)
    } else {
        method.call2(target, first_arg, second_arg)
    }
}

async fn storage_get(storage: &JsValue, key: &str) -> Result<Option<String>, JsValue> {
    let value = call_js_async_method(storage, "getItem", &JsValue::from_str(key)).await?;
    if value.is_null() || value.is_undefined() {
        Ok(None)
    } else {
        Ok(value.as_string())
    }
}

async fn storage_set(storage: &JsValue, key: &str, value: &str) -> Result<(), JsValue> {
    let payload = to_js_value(&json!({ "key": key, "value": value }))?;
    let _ = call_js_async_method(storage, "setItem", &payload).await?;
    Ok(())
}

async fn storage_remove(storage: &JsValue, key: &str) -> Result<(), JsValue> {
    let _ = call_js_async_method(storage, "removeItem", &JsValue::from_str(key)).await?;
    Ok(())
}

fn js_position_ms(value: f64) -> u64 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else if value >= u64::MAX as f64 {
        u64::MAX
    } else {
        value.round() as u64
    }
}

fn js_delta_ms(value: f64) -> i64 {
    if !value.is_finite() {
        0
    } else if value <= i64::MIN as f64 {
        i64::MIN
    } else if value >= i64::MAX as f64 {
        i64::MAX
    } else {
        value.round() as i64
    }
}

fn normalize_playback_rate(rate: f64) -> f64 {
    const PLAYBACK_RATE_OPTIONS: &[f64] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
    PLAYBACK_RATE_OPTIONS
        .iter()
        .copied()
        .min_by(|left, right| {
            (left - rate)
                .abs()
                .partial_cmp(&(right - rate).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal))
        })
        .unwrap_or(DEFAULT_PLAYBACK_RATE)
}

/// The file a playback decision settled on.
fn decided_media_source_id(decision_envelope: &Value) -> Option<String> {
    PlaybackDecisionSnapshot::graphql_value(decision_envelope)
        .ok()
        .and_then(|decision| json_string_at(decision, "/mediaSource/mediaSourceId"))
}

fn json_string_at(value: &Value, pointer: &str) -> Option<String> {
    value.pointer(pointer)?.as_str().map(ToString::to_string)
}

fn json_u64_at(value: &Value, pointer: &str) -> Option<u64> {
    value.pointer(pointer).and_then(Value::as_u64)
}

fn json_u32_at(value: &Value, pointer: &str) -> Option<u32> {
    json_u64_at(value, pointer).and_then(|value| u32::try_from(value).ok())
}

fn json_bool_at(value: &Value, pointer: &str) -> Option<bool> {
    value.pointer(pointer).and_then(Value::as_bool)
}

fn playable_runtime_ms(value: &Value) -> Option<u64> {
    json_u64_at(value, "/runtimeMs").or_else(|| json_u64_at(value, "/bookmark/runtimeMs"))
}

fn playable_bookmark_position_ms(value: &Value) -> Option<u64> {
    json_u64_at(value, "/bookmark/positionMs")
}

fn playable_resume_position_ms(value: &Value) -> Option<u64> {
    if value
        .pointer("/bookmark/resumable")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        playable_bookmark_position_ms(value)
    } else {
        None
    }
}

fn playable_chapters(value: Option<&Value>) -> &[Value] {
    value
        .and_then(|value| value.get("chapters"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn playable_next_up_entry(value: &Value) -> Option<Value> {
    value
        .get("nextUpEntry")
        .cloned()
        .filter(|entry| !entry.is_null())
}

fn next_up_entry_playable_ref(value: &Value) -> Option<String> {
    json_string_at(value, "/playableRef")
}

fn next_up_visible_for_position(snapshot: &PlaybackControllerSnapshot) -> bool {
    if snapshot.next_up_entry.is_none() {
        return false;
    }
    let Some(runtime_ms) = snapshot.logical_runtime_ms else {
        return false;
    };
    let remaining_ms = runtime_ms.saturating_sub(snapshot.logical_position_ms);
    // A very short episode would otherwise open with its own ending.
    remaining_ms <= NEXT_UP_VISIBLE_WINDOW_MS.min(runtime_ms / 5)
}

fn chapter_start_position_ms(chapters: &[Value], chapter_index: usize) -> Option<u64> {
    chapters
        .get(chapter_index)
        .and_then(|chapter| json_u64_at(chapter, "/startPositionMs"))
}

fn chapter_index_for_position_value(chapters: &[Value], position_ms: u64) -> Option<u32> {
    if chapters.is_empty() {
        return None;
    }
    let mut current_index = 0usize;
    for (index, chapter) in chapters.iter().enumerate() {
        let Some(start_position_ms) = json_u64_at(chapter, "/startPositionMs") else {
            continue;
        };
        if position_ms >= start_position_ms {
            current_index = index;
        }
    }
    u32::try_from(current_index).ok()
}

fn playback_method_is_direct_file(playback: &Value) -> bool {
    matches!(
        json_string_at(playback, "/session/selectedMethod").as_deref(),
        Some("DIRECT_FILE")
    )
}

fn playback_has_native_timeline(playback: &Value) -> bool {
    playback_method_is_direct_file(playback)
        || json_string_at(playback, "/delivery/variantManifestUrl")
            .is_some_and(|url| url.ends_with("/native-vod.m3u8"))
}

fn playback_requested_position_ms(playback: &Value) -> Option<u64> {
    json_u64_at(playback, "/lease/requestedPositionMs")
}

fn playback_runtime_ms(playback: &Value) -> Option<u64> {
    json_u64_at(playback, "/session/runtimeMs")
}

fn playback_pending_client_offset_ms(playback: &Value) -> Option<u64> {
    json_u64_at(playback, "/clientStartOffsetMs").filter(|offset_ms| *offset_ms > 0)
}

fn playback_desired_media_time_ms(playback: &Value, logical_position_ms: u64) -> Option<u64> {
    if playback_has_native_timeline(playback) {
        return Some(logical_position_ms);
    }
    playback_pending_client_offset_ms(playback)
}

fn is_retryable_hls_error_detail(detail: &str) -> bool {
    matches!(
        detail,
        "manifestLoadError"
            | "manifestLoadTimeout"
            | "levelLoadError"
            | "levelLoadTimeout"
            | "fragLoadError"
            | "fragLoadTimeout"
            | "audioTrackLoadError"
    )
}

fn logical_position_from_media_time(playback: &Value, current_time_ms: u64) -> u64 {
    if playback_method_is_direct_file(playback) {
        return current_time_ms;
    }
    let origin_ms = json_u64_at(playback, "/lease/mediaTimeOriginMs").unwrap_or(0);
    origin_ms.saturating_add(current_time_ms)
}

fn playback_attach_strategy(playback_profile: &Value, playback: &Value) -> PlaybackAttachStrategy {
    if playback_method_is_direct_file(playback) {
        return PlaybackAttachStrategy::DirectFile;
    }

    let browser_family = json_string_at(playback_profile, "/browserFamily")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_webkit = matches!(browser_family.as_str(), "safari" | "webkit");
    let supports_native_hls = json_bool_at(playback_profile, "/supportsNativeHls").unwrap_or(false);
    let supports_managed_hls = json_bool_at(playback_profile, "/supportsManagedHls")
        .unwrap_or_else(|| {
            !is_webkit && json_bool_at(playback_profile, "/supportsHlsFmp4").unwrap_or(false)
        });

    if is_webkit && supports_native_hls {
        PlaybackAttachStrategy::NativeHls
    } else if supports_managed_hls {
        PlaybackAttachStrategy::HlsJs
    } else if supports_native_hls {
        PlaybackAttachStrategy::NativeHls
    } else {
        PlaybackAttachStrategy::HlsJs
    }
}

fn subtitle_track_requires_transcode(playback: &Value, track_index: Option<u32>) -> bool {
    let Some(track_index) = track_index else {
        return false;
    };
    playback
        .pointer("/subtitleTracks")
        .and_then(Value::as_array)
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|track| json_u32_at(track, "/streamIndex") == Some(track_index))
        })
        .and_then(|track| track.get("requiresTranscode"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn subtitle_track_switch_requires_restart(playback: &Value, track_index: Option<u32>) -> bool {
    let Some(track_index) = track_index else {
        return false;
    };
    playback
        .pointer("/subtitleTracks")
        .and_then(Value::as_array)
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|track| json_u32_at(track, "/streamIndex") == Some(track_index))
        })
        .and_then(|track| json_string_at(track, "/switchPolicy"))
        .map(|policy| policy == "RESTART_PLAYBACK")
        .unwrap_or_else(|| subtitle_track_requires_transcode(playback, Some(track_index)))
}

fn parse_id<T: FromStr>(value: &str) -> Result<T, JsValue>
where
    T::Err: std::fmt::Display,
{
    value
        .parse::<T>()
        .map_err(|error| js_error(error.to_string()))
}

#[derive(Debug, Clone)]
struct UserIdentityParts {
    id: String,
    username: String,
    display_name: String,
    disabled: bool,
    role: GraphqlRole,
    policy: UserPolicyDto,
}

fn browser_session_state(
    viewer: UserIdentityParts,
    access: ViewerAccessDto,
    session: SessionDto,
    access_token: String,
    access_token_expires_at_ms: String,
) -> Result<BrowserSessionState, JsValue> {
    Ok(BrowserSessionState {
        viewer: UserAccount {
            profile: UserProfile {
                id: parse_id(&viewer.id)?,
                username: viewer.username,
                display_name: viewer.display_name,
                role: viewer.role.into(),
                disabled: viewer.disabled,
            },
            policy: UserPolicy {
                remote_access_allowed: viewer.policy.remote_access_allowed,
                playback_allowed: viewer.policy.playback_allowed,
                download_allowed: viewer.policy.download_allowed,
                transcoding_allowed: viewer.policy.transcoding_allowed,
                max_active_sessions: viewer
                    .policy
                    .max_active_sessions
                    .map(|value| {
                        u32::try_from(value).map_err(|_| js_error("invalid maxActiveSessions"))
                    })
                    .transpose()?,
            },
        },
        access: ViewerAccess {
            global: access.global.into_iter().map(Into::into).collect(),
            libraries: access
                .libraries
                .into_iter()
                .map(|access| {
                    Ok(volt_model::identity::access::LibraryAccess {
                        library_id: parse_id(&access.library_id)?,
                        actions: access.actions.into_iter().map(Into::into).collect(),
                    })
                })
                .collect::<Result<Vec<_>, JsValue>>()?,
            devices: access
                .devices
                .into_iter()
                .map(|access| {
                    Ok(volt_model::identity::access::DeviceAccess {
                        device_id: parse_id(&access.device_id)?,
                        actions: access.actions.into_iter().map(Into::into).collect(),
                    })
                })
                .collect::<Result<Vec<_>, JsValue>>()?,
            sessions: access
                .sessions
                .into_iter()
                .map(|access| {
                    Ok(volt_model::identity::access::SessionAccess {
                        session_id: parse_id(&access.session_id)?,
                        actions: access.actions.into_iter().map(Into::into).collect(),
                    })
                })
                .collect::<Result<Vec<_>, JsValue>>()?,
        },
        session: SessionSummary {
            id: parse_id(&session.id)?,
            user_id: parse_id(&session.user_id)?,
            device_id: parse_id(&session.device_id)?,
            authentication_method: session.authentication.into(),
            last_seen_at: TimestampMs(
                session
                    .last_seen_at_ms
                    .parse::<u64>()
                    .map_err(js_error_from)?,
            ),
            revoked: session.revoked,
        },
        access_token,
        access_token_expires_at_ms: access_token_expires_at_ms
            .parse::<u64>()
            .map_err(js_error_from)?,
    })
}

/// Absent values reach JavaScript as `null`, as the shared types promise. The default
/// is `undefined`, which slips past every `=== null` check in the clients.
fn to_value<T: Serialize + ?Sized>(value: &T) -> Result<JsValue, serde_wasm_bindgen::Error> {
    value.serialize(&serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true))
}

fn to_js_value<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    to_value(value).map_err(js_error_from)
}

fn js_to_json(value: JsValue) -> Result<Value, JsValue> {
    from_value(value).map_err(js_error_from)
}

fn js_error(message: impl Into<String>) -> JsValue {
    JsValue::from_str(&message.into())
}

/// A JS `Error` carrying a machine-readable `code`, so the app can tell a
/// client-authorisation failure from an ordinary one.
fn js_coded_error(message: impl Into<String>, code: &str) -> JsValue {
    let error = js_sys::Error::new(&message.into());
    let _ = Reflect::set(&error, &JsValue::from_str("code"), &JsValue::from_str(code));
    error.into()
}

fn js_error_from(error: impl std::fmt::Display) -> JsValue {
    js_error(error.to_string())
}

fn graphql_error_code(error: &GraphqlError) -> Option<&str> {
    error.extensions.code.as_deref()
}

fn js_string(value: &JsValue) -> String {
    value.as_string().unwrap_or_else(|| format!("{value:?}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        PlaybackAttachStrategy, PlaybackControllerSnapshot, graphql_request_payload,
        next_up_visible_for_position, playback_attach_strategy,
    };

    #[test]
    fn native_vod_seek_and_resume_use_absolute_media_time() {
        let playback = json!({
            "session": { "selectedMethod": "HLS_TRANSCODE" },
            "lease": { "mediaTimeOriginMs": 0 },
            "delivery": { "variantManifestUrl": "/media/leases/example/native-vod.m3u8" },
            "clientStartOffsetMs": 1_200_000
        });
        assert!(super::playback_has_native_timeline(&playback));
        assert_eq!(super::playback_desired_media_time_ms(&playback, 1_200_000), Some(1_200_000));
        assert_eq!(super::logical_position_from_media_time(&playback, 2_400_000), 2_400_000);
        assert!(!super::playback_has_native_timeline(&json!({
            "session": { "selectedMethod": "HLS_TRANSCODE" },
            "delivery": { "variantManifestUrl": "/media/leases/example/variant.m3u8" }
        })));
    }

    #[test]
    fn a_playlist_decides_what_follows_only_the_title_it_names() {
        let episode = json!({ "playableRef": "episode:1", "nextUpEntry": { "playableRef": "episode:2" } });
        let next = |queued_next| {
            super::PlaybackControllerState { queued_next, ..Default::default() }
                .next_up_entry_for(&episode)
                .and_then(|entry| super::next_up_entry_playable_ref(&entry))
        };
        let movie = json!({ "playableRef": "movie:9" });
        assert_eq!(next(None).as_deref(), Some("episode:2"));
        assert_eq!(next(Some(("episode:1".into(), Some(movie.clone())))).as_deref(), Some("movie:9"));
        assert_eq!(next(Some(("episode:1".into(), None))), None);
        assert_eq!(next(Some(("episode:7".into(), Some(movie)))).as_deref(), Some("episode:2"));
    }

    #[test]
    fn next_up_waits_for_the_end_even_in_a_very_short_episode() {
        let at = |runtime_ms, position_ms| {
            next_up_visible_for_position(&PlaybackControllerSnapshot {
                next_up_entry: Some(json!({ "playableRef": "episode:2" })),
                logical_runtime_ms: Some(runtime_ms),
                logical_position_ms: position_ms,
                ..Default::default()
            })
        };
        assert!(!at(2_000, 0));
        assert!(at(2_000, 1_700));
        assert!(!at(1_320_000, 1_290_000));
        assert!(at(1_320_000, 1_301_000));
    }

    #[test]
    fn graphql_request_payload_preserves_variables() {
        let payload = graphql_request_payload(
            "query Example($input: String!) { example(input: $input) }",
            json!({ "input": "value" }),
            None,
        );
        assert_eq!(payload["variables"]["input"], "value");
    }

    #[test]
    fn playback_attach_strategy_prefers_native_hls_on_webkit() {
        let strategy = playback_attach_strategy(
            &json!({
                "browserFamily": "safari",
                "supportsNativeHls": true,
                "supportsManagedHls": true,
                "supportsHlsFmp4": true
            }),
            &json!({
                "session": { "selectedMethod": "HLS_TRANSCODE" }
            }),
        );
        assert_eq!(strategy, PlaybackAttachStrategy::NativeHls);
    }

    #[test]
    fn playback_attach_strategy_prefers_hls_js_when_managed_hls_is_available() {
        let strategy = playback_attach_strategy(
            &json!({
                "browserFamily": "chrome",
                "supportsNativeHls": false,
                "supportsManagedHls": true,
                "supportsHlsFmp4": true
            }),
            &json!({
                "session": { "selectedMethod": "HLS_TRANSCODE" }
            }),
        );
        assert_eq!(strategy, PlaybackAttachStrategy::HlsJs);
    }

    #[test]
    fn playback_attach_strategy_falls_back_to_native_hls_when_only_native_is_available() {
        let strategy = playback_attach_strategy(
            &json!({
                "browserFamily": "unknown",
                "supportsNativeHls": true,
                "supportsManagedHls": false,
                "supportsHlsFmp4": false
            }),
            &json!({
                "session": { "selectedMethod": "HLS_TRANSCODE" }
            }),
        );
        assert_eq!(strategy, PlaybackAttachStrategy::NativeHls);
    }
}
