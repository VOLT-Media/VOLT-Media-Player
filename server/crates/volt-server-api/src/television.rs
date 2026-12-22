//! TV installations expose the player, never server administration, even for an owner.
//! Device classification is a product boundary, not hardware attestation.
use std::{collections::HashSet, sync::Arc};

use async_graphql::{
    ServerError, ServerResult, Variables,
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextParseQuery},
    parser::types::{ExecutableDocument, OperationType, Selection, SelectionSet},
};

use crate::context::RequestClient;

#[derive(Clone, Copy, Default)]
pub(crate) struct RequestDisplay {
    pub television: bool,
}

pub(crate) fn television_platform(platform: &str) -> bool {
    matches!(
        platform.to_ascii_lowercase().as_str(),
        "tv" | "television"
            | "androidtv"
            | "android_tv"
            | "flutter_android_tv"
            | "googletv"
            | "google_tv"
            | "firetv"
            | "fire_tv"
            | "appletv"
            | "tvos"
            | "vidaa"
            | "roku"
            | "tizen_tv"
            | "webos"
            | "webos_tv"
    )
}

pub(crate) fn television_user_agent(user_agent: &str) -> bool {
    let ua = user_agent.to_ascii_lowercase();
    [
        "smart-tv",
        "smart tv",
        "smarttv",
        "hbbtv",
        "appletv",
        "googletv",
        "android tv",
        "web0s",
        "netcast",
        "viera",
        "bravia",
        "vidaa",
        "hisense tv",
        "roku/",
    ]
    .iter()
    .any(|marker| ua.contains(marker))
        || (ua.contains("tizen") && ua.contains(" tv"))
        || ua
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word.starts_with("aft") && word.len() > 3)
}

pub(crate) fn is_television(
    display: Option<&RequestDisplay>,
    client: Option<&RequestClient>,
) -> bool {
    display.is_some_and(|display| display.television)
        || client
            .and_then(|client| client.client.as_ref())
            .is_some_and(|client| television_platform(&client.platform))
}

fn player_field(kind: OperationType, name: &str) -> bool {
    if name == "__typename" {
        return true;
    }
    match kind {
        OperationType::Query => matches!(
            name,
            "liveTv"
                | "liveTvStatus"
                | "liveTvRecordingList"
                | "kodiMenu"
                | "kodiMenuEntries"
                | "clientAuthorizationStatus"
                | "serverIdentity"
                | "viewer"
                | "session"
                | "currentDevice"
                | "authProviders"
                | "ownerBootstrapStatus"
                | "playerLibraries"
                | "musicAlbums"
                | "books"
                | "book"
                | "liveTvRecordings"
                | "titleCredits"
                | "person"
                | "searchPeople"
                | "pluginPages"
                | "pluginPage"
                | "playerHome"
                | "playerLibrary"
                | "playerLibraryIndex"
                | "playerLibraryTitles"
                | "playerSearch"
                | "playerTitle"
                | "playerSeason"
                | "playableForWatch"
                | "movies"
                | "movie"
                | "seriesList"
                | "seriesDetail"
                | "search"
                | "discoveryNavigation"
                | "discoveryCatalog"
                | "discoveryHome"
                | "discoveryCategories"
                | "discoveryCategory"
                | "recommendations"
                | "recommendationTarget"
                | "playbackCapabilities"
                | "playableVersions"
                | "playbackBookmark"
                | "playbackBookmarkForPlayable"
                | "playbackDecision"
                | "playbackDecisionForPlayable"
                | "playbackSession"
                | "activePlaybackSessionsForPlayable"
                | "displayPreferences"
                | "userItemData"
                | "userItemDataForPlayable"
                | "collection"
                | "collections"
                | "collectionsContainingItem"
                | "playlist"
                | "playlists"
                | "primaryArtwork"
                | "primaryArtworkForItem"
                | "primaryArtworkForPlayable"
                | "subtitles"
                | "trickplayTiles"
                | "seekArtifact"
                | "clientInvalidationHistory"
        ),
        OperationType::Mutation => matches!(
            name,
            "requestClientAuthorization"
                | "signIn"
                | "signInBrowser"
                | "signInBrowserWithQuickConnect"
                | "signInWithQuickConnect"
                | "saveBookProgress"
                | "forgetBookProgress"
                | "refreshSession"
                | "refreshBrowserSession"
                | "signOut"
                | "signOutBrowser"
                | "lockProfile"
                | "createAccount"
                | "createAccountBrowser"
                | "changeMyPassword"
                | "completeRequiredPasswordChange"
                | "renameCurrentDevice"
                | "updateDeviceCapabilities"
                | "prepareTrailer"
                | "runPluginAction"
                | "startLiveTv"
                | "startLiveTvSession"
                | "recordLiveTvProgramme"
                | "stopLiveTvRecording"
                | "stopLiveTv"
                | "scheduleLiveTvRecording"
                | "cancelLiveTvRecording"
                | "deleteLiveTvRecording"
                | "startPlayback"
                | "startPlaybackForPlayable"
                | "setPlayableVersion"
                | "setPlaybackBookmarkPosition"
                | "setPlaybackBookmarkPositionForPlayable"
                | "seekPlaybackSession"
                | "reportPlaybackProgress"
                | "pingPlaybackSession"
                | "endPlaybackSession"
                | "saveDisplayPreferences"
                | "setUserItemFavorite"
                | "setUserItemFavoriteForPlayable"
                | "setUserItemPlayed"
                | "setUserItemsPlayed"
                | "setUserItemPlayedForPlayable"
                | "setUserItemRating"
                | "setUserItemRatingForPlayable"
                | "recordRecommendationInteractions"
                | "createCollection"
                | "renameCollection"
                | "deleteCollection"
                | "addCollectionItems"
                | "removeCollectionItems"
                | "createPlaylist"
                | "updatePlaylist"
                | "deletePlaylist"
                | "addPlaylistItems"
                | "movePlaylistItem"
                | "removePlaylistItems"
                | "updatePlaylistShare"
                | "removePlaylistShare"
        ),
        OperationType::Subscription => matches!(
            name,
            "clientInvalidations"
                | "playbackEvents"
                | "playbackBookmarkEvents"
                | "playbackSessionEvents"
                | "displayPreferencesEvents"
                | "userItemDataEvents"
                | "collectionEvents"
                | "playlistEvents"
        ),
    }
}

fn player_selection(
    document: &ExecutableDocument,
    selection: &SelectionSet,
    kind: OperationType,
    visiting: &mut HashSet<String>,
) -> bool {
    selection
        .items
        .iter()
        .all(|selection| match &selection.node {
            Selection::Field(field) => player_field(kind, field.node.name.node.as_str()),
            Selection::InlineFragment(fragment) => {
                player_selection(document, &fragment.node.selection_set.node, kind, visiting)
            }
            Selection::FragmentSpread(fragment) => {
                let name = fragment.node.fragment_name.node.as_str();
                if !visiting.insert(name.to_owned()) {
                    return false;
                }
                let allowed = document.fragments.get(name).is_some_and(|fragment| {
                    player_selection(document, &fragment.node.selection_set.node, kind, visiting)
                });
                visiting.remove(name);
                allowed
            }
        })
}

pub(crate) struct TelevisionPlayerOnly;
impl ExtensionFactory for TelevisionPlayerOnly {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(Self)
    }
}
#[async_graphql::async_trait::async_trait]
impl Extension for TelevisionPlayerOnly {
    async fn parse_query(
        &self,
        ctx: &ExtensionContext<'_>,
        query: &str,
        variables: &Variables,
        next: NextParseQuery<'_>,
    ) -> ServerResult<ExecutableDocument> {
        let document = next.run(ctx, query, variables).await?;
        if is_television(
            ctx.data_opt::<RequestDisplay>(),
            ctx.data_opt::<RequestClient>(),
        ) && !document.operations.iter().all(|(_, operation)| {
            player_selection(
                &document,
                &operation.node.selection_set.node,
                operation.node.ty,
                &mut HashSet::new(),
            )
        }) {
            let mut error = ServerError::new(
                "Server settings are unavailable on TV. Use VOLT on a phone or computer.",
                None,
            );
            let mut extensions = async_graphql::ErrorExtensionValues::default();
            extensions.set("code", "TV_ADMIN_DISABLED");
            error.extensions = Some(extensions);
            return Err(error);
        }
        Ok(document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shipped_player_requests_remain_available_on_televisions() {
        use volt_client_core::{
            devices::graphql as devices, identity::graphql as identity,
            library::graphql as library, personalization::graphql as personal,
            playback::graphql as playback, saved_lists::graphql as saved,
        };
        let saved_lists = [
            saved::saved_lists_query(),
            saved::saved_collection_query(),
            saved::saved_playlist_query(),
        ];
        let saved_changes =
            saved::SAVED_LIST_OPERATIONS.map(|name| saved::saved_list_mutation(name).unwrap());
        // Check the requests used by both native and WASM clients, so adding
        // the TV boundary cannot silently break their browse/playback flow.
        for query in [
            library::LOAD_PLAYER_LIBRARIES_QUERY,
            library::LOAD_PLAYER_HOME_QUERY,
            library::LOAD_PLAYER_LIBRARY_QUERY,
            library::LOAD_PLAYER_SEARCH_QUERY,
            library::LOAD_PLAYER_TITLE_QUERY,
            library::LOAD_PLAYER_SEASON_QUERY,
            identity::LOAD_VIEWER_QUERY,
            identity::LOAD_CURRENT_SESSION_QUERY,
            identity::REFRESH_SESSION_MUTATION,
            identity::SIGN_OUT_MUTATION,
            identity::CHANGE_MY_PASSWORD_MUTATION,
            devices::LOAD_CURRENT_DEVICE_QUERY,
            personal::LOAD_DISPLAY_PREFERENCES_QUERY,
            personal::SAVE_DISPLAY_PREFERENCES_MUTATION,
            personal::SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION,
            personal::SET_USER_ITEM_PLAYED_MUTATION,
            personal::SET_USER_ITEMS_PLAYED_MUTATION,
            personal::SET_USER_ITEM_RATING_MUTATION,
            // Sent by the web player itself rather than the shared client.
            "query { musicAlbums { id } }",
            "query { books(started: true) { id } }",
            "query { book(id: \"1\") { chapters { title } } }",
            "mutation { saveBookProgress(input: {}) { updatedAtMs } }",
            "mutation { forgetBookProgress(bookId: \"1\") }",
            "query { liveTvStatus(guide: true) { channels { id } } }",
            "query { kodiMenuEntries(sourceId: \"1\", folder: \"live\") { id } }",
            "mutation { startLiveTvSession(channelId: \"1\") { streamUrl } }",
            "query { liveTvRecordingList { id } }",
            "mutation { recordLiveTvProgramme(channelId: \"1\", startsAt: 0) { id } }",
            "mutation { stopLiveTvRecording(id: \"1\") { id } }",
            // Still sent by apps that were installed before the typed fields.
            "query { liveTv(guide: true, refresh: false) }",
            "query { kodiMenu(sourceId: \"1\", folder: \"live\") }",
            "mutation { startLiveTv(channelId: \"1\") }",
            "query { liveTvRecordings }",
            "mutation { scheduleLiveTvRecording(channelId: \"1\", startsAt: \"0\") }",
            "mutation { cancelLiveTvRecording(id: \"1\") }",
            "mutation { deleteLiveTvRecording(id: \"1\") }",
            "query { pluginPages(language: \"en\") }",
            "query { pluginPage(plugin: \"a\", page: \"b\", language: \"en\") }",
            "mutation { runPluginAction(plugin: \"a\", page: \"b\", action: \"c\", language: \"en\") }",
            "query { titleCredits(itemId: \"1\") { position } }",
            "query { searchPeople(query: \"al\") { id } }",
            "query { playerLibraryIndex(slug: \"films\") { titleRef } }",
            "query { playerLibraryTitles(slug: \"films\", titleRefs: []) { titleRef } }",
            "query { person(id: \"1\") { id } }",
            playback::LOAD_PLAYABLE_FOR_WATCH_QUERY,
            playback::PLAYABLE_VERSIONS_QUERY,
            playback::SET_PLAYABLE_VERSION_MUTATION,
            playback::PLAYBACK_DECISION_FOR_PLAYABLE_QUERY,
            playback::ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY,
            playback::START_PLAYBACK_FOR_PLAYABLE_MUTATION,
            playback::SEEK_PLAYBACK_MUTATION,
            playback::REPORT_PLAYBACK_PROGRESS_MUTATION,
            playback::PING_PLAYBACK_SESSION_MUTATION,
            playback::END_PLAYBACK_SESSION_MUTATION,
            playback::SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION,
            volt_client_core::projection::event::CLIENT_INVALIDATION_HISTORY_QUERY,
            volt_client_core::projection::event::CLIENT_INVALIDATIONS_SUBSCRIPTION,
        ]
        .into_iter()
        .chain(saved_lists.iter().map(String::as_str))
        .chain(saved_changes)
        {
            let document = async_graphql::parser::parse_query(query).unwrap();
            assert!(
                document
                    .operations
                    .iter()
                    .all(|(_, operation)| player_selection(
                        &document,
                        &operation.node.selection_set.node,
                        operation.node.ty,
                        &mut HashSet::new(),
                    )),
                "Player request blocked on TV: {query}"
            );
        }
    }
    /// The Apple TV app is written in Swift, so nothing but this ties its requests to the schema.
    #[tokio::test(flavor = "multi_thread")]
    async fn apple_tv_requests_are_valid() {
        let source = include_str!("../../../../client/apps/tv/appletv/VoltTV/Core/Queries.swift");
        let queries = source.split("\"\"\"").skip(1).step_by(2).map(str::to_owned).collect::<Vec<_>>();
        assert!(queries.len() > 20, "the app's requests were not found");
        check_app_requests("Apple TV", &queries).await;
    }
    /// The Roku app keeps each request in a file named after its operation.
    #[tokio::test(flavor = "multi_thread")]
    async fn roku_requests_are_valid() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../client/apps/tv/roku/app/graphql");
        let mut queries = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let query = std::fs::read_to_string(&path).unwrap();
            let name = path.file_stem().unwrap().to_str().unwrap();
            assert!(
                query.starts_with(&format!("query {name}")) || query.starts_with(&format!("mutation {name}")),
                "{name} holds another operation"
            );
            queries.push(query);
        }
        assert!(queries.len() > 15, "the app's requests were not found");
        check_app_requests("Roku", &queries).await;
    }
    async fn check_app_requests(app_name: &str, queries: &[String]) {
        let directory = tempfile::tempdir().unwrap();
        let config = volt_server_core::config::AppConfig {
            database_path: directory.path().join("volt.sqlite3"),
            search_data_dir: directory.path().join("search"),
            ..Default::default()
        };
        let app = Arc::new(volt_server_core::app::App::new(config).unwrap());
        let schema = crate::schema::build_schema(app);
        for query in queries {
            let document = async_graphql::parser::parse_query(query).unwrap();
            assert!(
                document.operations.iter().all(|(_, operation)| player_selection(
                    &document,
                    &operation.node.selection_set.node,
                    operation.node.ty,
                    &mut HashSet::new(),
                )),
                "{app_name} request blocked: {query}"
            );
            // An operation nobody asked for is checked against the schema but never run.
            let probe = format!("{query}\nquery Probe {{ __typename }}");
            let errors = schema
                .execute(async_graphql::Request::new(probe).operation_name("Probe"))
                .await
                .errors;
            assert!(errors.is_empty(), "{errors:?} in {query}");
        }
    }
    #[test]
    fn detects_tv_devices_without_treating_desktops_or_phones_as_tvs() {
        for ua in [
            "Mozilla/5.0 (SMART-TV; Linux; Tizen 6.5)",
            "Mozilla/5.0 VIDAA/7.0",
            "Roku/DVP-15.1 (15.1.4.3321-91)",
            "Mozilla/5.0 (Linux; Android 9; AFTMM)",
        ] {
            assert!(television_user_agent(ua), "{ua}");
        }
        for ua in [
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
            "Mozilla/5.0 (Linux; Android 14; Pixel Tablet)",
            "Mozilla/5.0 (Linux; Android 12; Hisense E50)",
            "Mozilla/5.0 (Tizen 4.0; SAMSUNG SM-R800)",
        ] {
            assert!(!television_user_agent(ua), "{ua}");
        }
        assert!(television_platform("flutter_android_tv"));
        assert!(!television_platform("flutter_android"));
    }
    #[test]
    fn quick_connect_sign_in_is_available_on_televisions() {
        // The web client's TV sign-in screen sends exactly this mutation.
        let doc = async_graphql::parser::parse_query(
            "mutation SignInBrowserWithQuickConnect($secret:String!,$device:DeviceRegistrationInput!){signInBrowserWithQuickConnect(secret:$secret,device:$device){viewer{id}}}",
        )
        .unwrap();
        assert!(doc.operations.iter().all(|(_, op)| player_selection(
            &doc,
            &op.node.selection_set.node,
            op.node.ty,
            &mut HashSet::new()
        )));
    }

    #[test]
    fn aliases_fragments_and_mutations_cannot_hide_admin_operations() {
        for query in [
            "{ harmless: users { id } }",
            "query { ...Settings } fragment Settings on QueryRoot { operationsDashboard { __typename } }",
            "mutation { rotateJwtSigningKey }",
            "subscription { events { sequence } }",
        ] {
            let doc = async_graphql::parser::parse_query(query).unwrap();
            assert!(
                !doc.operations.iter().all(|(_, op)| player_selection(
                    &doc,
                    &op.node.selection_set.node,
                    op.node.ty,
                    &mut HashSet::new()
                )),
                "{query}"
            );
        }
        let doc =
            async_graphql::parser::parse_query("{ playerHome { __typename } discoveryCategories }")
                .unwrap();
        assert!(doc.operations.iter().all(|(_, op)| player_selection(
            &doc,
            &op.node.selection_set.node,
            op.node.ty,
            &mut HashSet::new()
        )));
    }
}
