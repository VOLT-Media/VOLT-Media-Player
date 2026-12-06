# Volt Authoritative GraphQL Schema

This document is the authoritative target for Volt's public GraphQL contract.

It is intentionally:

- product-shaped rather than crate-shaped
- end-state oriented rather than scaffold oriented
- informed by Jellyfin's mature API surface without copying Jellyfin's REST shape

When humans or agents add API fields, mutations, or subscriptions, this document should be treated as the review baseline for whether the change belongs in Volt's long-term public surface.

## Audit Basis

This document was written after an exhaustive route-level review of the local Jellyfin server API checkout at:

- [`Jellyfin.Api/Controllers`](https://github.com/jellyfin/jellyfin/tree/master/Jellyfin.Api/Controllers)

The reviewed surface includes:

- `60` controller files
- `398` route annotations across `GET`, `POST`, `PUT`, and `DELETE`

The largest REST surfaces in Jellyfin are:

- `LiveTvController.cs`: `41` endpoints
- `ImageController.cs`: `30` endpoints
- `LibraryController.cs`: `25` endpoints
- `SyncPlayController.cs`: `22` endpoints
- `UserLibraryController.cs`: `20` endpoints
- `UserController.cs`: `18` endpoints
- `SessionController.cs`: `16` endpoints
- `PlaystateController.cs`: `14` endpoints

That audit matters because it shows where a media server eventually grows real complexity:

- library browsing and admin
- playback decisions and session reporting
- per-user media state
- metadata and artwork workflows
- subtitles, lyrics, trickplay, and other derived artifacts
- plugin lifecycle and operator tooling

Volt should learn from that scope without inheriting Jellyfin's historical REST duplication, legacy routes, or query-parameter sprawl.

## Core Rules

The GraphQL surface for Volt follows these rules:

- queries describe authoritative current state
- mutations describe semantic actions, not storage writes
- subscriptions describe ongoing change and are backed by Volt's single canonical event spine
- GraphQL exposes Volt-owned product concepts, not SQLite rows, ffmpeg arguments, or plugin host internals
- typed filter objects replace REST query-parameter explosions
- typed domain objects replace stringly typed payloads wherever GraphQL is the public contract
- raw binary media, image bytes, subtitle bytes, HLS playlists, and file downloads do not move through GraphQL

Volt is not trying to mirror Jellyfin endpoint-for-endpoint.

Volt is translating Jellyfin's proven product domains into a cleaner semantic control plane.

## Scope

This authoritative schema covers the Volt product areas that are currently architecturally committed:

- identity and sessions
- library administration
- library browsing and discovery
- taxonomy and media relationships
- playback decisions and active playback sessions
- per-user media state and client display preferences
- devices and notifications
- metadata and artwork management
- derived artifacts such as subtitles, lyrics, trickplay, chapters, segments, and attachments
- plugins, packages, maintenance tasks, backups, and operator visibility

This authoritative schema does not currently include:

- live TV
- DVR workflows
- IPTV ingestion or guide management
- channel-platform style internet content
- SyncPlay-style coordinated watch parties
- dashboard-page composition endpoints
- raw filesystem browsing as a general client feature

If Volt later chooses to adopt one of those areas, this document should be revised explicitly rather than letting it sneak into the API piecemeal.

## Current Identity Slice

Volt's currently implemented identity and account-administration surface now includes:

- queries
  - `viewer`
  - `session`
  - `users`
  - `user(id)`
  - `sessions`
  - `authProviders`
- authentication mutations
  - `signIn(input: SignInInput!): SessionAuthenticationPayload!`
  - `bootstrapOwner(input: BootstrapOwnerInput!): SessionAuthenticationPayload!`
  - `refreshSession(input: RefreshSessionInput!): SessionAuthenticationPayload!`
  - `signOut(sessionId: ID): Boolean!`
- account administration mutations
  - `setUserDisplayName(userId: ID!, displayName: String!): User!`
  - `setUserRole(userId: ID!, role: AssignableRole!): User!`
  - `setUserDisabled(userId: ID!, disabled: Boolean!): User!`
  - `setUserPolicy(input: SetUserPolicyInput!): User!`
  - `changeMyPassword(input: ChangeMyPasswordInput!): SessionAuthenticationPayload!`
  - `setUserPassword(input: SetUserPasswordInput!): Boolean!`
  - `revokeUserSessions(userId: ID!): Int!`
  - `rotateJwtSigningKey: Boolean!`

Current identity-shape rules:

- `Viewer` and `User` expose `policy: UserPolicy!`
- `Viewer` also exposes `access: ViewerAccess!`
- `AssignableRole` currently includes only `USER`, `OPERATOR`, and `ADMIN`
- `changeMyPassword` is the self-service password path and returns fresh session credentials
- `setUserPassword` is the admin path for another user and revokes that user's sessions
- `rotateJwtSigningKey` is the admin-only server-wide access-token invalidation path
- the last enabled admin cannot be disabled or demoted through the API
- `maxActiveSessions` is enforced at sign-in and refresh boundaries, not on every ordinary authenticated request

## Jellyfin REST To Volt GraphQL Mapping

These Jellyfin REST controller groups were reviewed and mapped into Volt domains.

### Identity, Users, and Auth

Jellyfin controllers:

- `UserController`
- `QuickConnectController`
- `ApiKeyController`
- auth-provider endpoints in `SessionController`

Volt GraphQL translation:

- one identity domain with viewer, users, sessions, API keys, auth providers, quick connect, and password reset flows
- no duplicated `/Users/{userId}/...` legacy route variants
- no transport-shaped auth responses leaking into unrelated domains

### Library Administration

Jellyfin controllers:

- `LibraryStructureController`
- administrative surfaces in `LibraryController`
- `EnvironmentController`

Volt GraphQL translation:

- `LibraryRoot` stays a first-class administrative concept
- library root add, update, remove, and scan are semantic mutations
- path validation may exist as an admin helper, but raw filesystem browsing is not a core app surface

### Library Browsing, Discovery, and Taxonomy

Jellyfin controllers:

- `ItemsController`
- `UserLibraryController`
- `UserViewsController`
- `LibraryController`
- `MoviesController`
- `TvShowsController`
- `ArtistsController`
- `GenresController`
- `MusicGenresController`
- `StudiosController`
- `PersonsController`
- `YearsController`
- `SearchController`
- `SuggestionsController`
- `FilterController`
- `TrailersController`
- `InstantMixController`
- `CollectionController`
- `PlaylistsController`

Volt GraphQL translation:

- one cohesive library and discovery surface with typed filter inputs
- no explosion of route aliases by item kind or user-id placement
- special views such as `nextUp`, `upcomingEpisodes`, `similarItems`, `suggestions`, and `instantMix` remain semantic query fields because they represent real product concepts

### Playback, Sessions, Devices, and Playstate

Jellyfin controllers:

- `MediaInfoController`
- `PlaystateController`
- `SessionController`
- `DevicesController`

Volt GraphQL translation:

- playback decisions are explicit typed queries
- playback sessions are explicit typed objects
- playback reporting and remote-control actions are semantic mutations
- devices remain durable entities, not request metadata
- notifications are modeled separately from device identity

### Metadata, Artwork, and Derived Artifacts

Jellyfin controllers:

- `ItemLookupController`
- `ItemUpdateController`
- `ItemRefreshController`
- `RemoteImageController`
- `ImageController`
- `SubtitleController`
- `LyricsController`
- `TrickplayController`
- `MediaSegmentsController`
- `VideoAttachmentsController`

Volt GraphQL translation:

- metadata refresh, remote metadata lookup, and metadata application are explicit semantic actions
- artwork, subtitles, lyrics, trickplay, segments, and attachments are first-class domain surfaces
- GraphQL exposes descriptors, manifests, refresh state, and management actions
- actual file and stream bytes stay on dedicated HTTP endpoints

### Plugins and Operations

Jellyfin controllers:

- `PluginsController`
- `PackageController`
- `ScheduledTasksController`
- `ActivityLogController`
- `SystemController`
- `ConfigurationController`
- `BackupController`
- `StartupController`
- `LocalizationController`
- `BrandingController`
- `TimeSyncController`
- `ClientLogController`

Volt GraphQL translation:

- plugin lifecycle and package repositories are first-class operator features
- maintenance tasks, backups, startup/setup state, health, and activity log are first-class operator features
- web-admin page composition and CSS-serving do not define Volt's public API shape

### HTTP-Only Media Delivery

Jellyfin controllers:

- `AudioController`
- `VideosController`
- `DynamicHlsController`
- `HlsSegmentController`
- `UniversalAudioController`

Volt translation:

- GraphQL is the control plane
- HTTP remains the media delivery plane
- GraphQL returns playback decisions, stream manifests, asset descriptors, and URLs
- GraphQL does not transport media bytes, image bytes, subtitle bytes, or trickplay tile JPGs

## Authoritative Root Schema

This is the intended end-state root surface for Volt.

It is authoritative about the shape and domain layout even though not every field is implemented yet.

```graphql
scalar DateTime
scalar JSON
scalar Long

type Query {
  viewer: Viewer
  users(filter: UserFilterInput): [User!]!
  user(id: ID!): User
  publicUsers: [PublicUser!]!
  session: Session
  sessions(filter: SessionFilterInput): [Session!]!
  authProviders: [AuthProvider!]!
  passwordResetProviders: [PasswordResetProvider!]!
  apiKeys: [ApiKey!]!

  libraryRoots: [LibraryRoot!]!
  libraryRoot(id: ID!): LibraryRoot
  libraries: [Library!]!
  library(id: ID!): Library
  libraryItem(id: ID!): LibraryItem
  libraryItems(
    filter: LibraryItemFilterInput
    page: ConnectionPageInput
  ): LibraryItemConnection!
  userViews: [UserView!]!
  collection(id: ID!): Collection
  collections(
    filter: CollectionFilterInput
    page: ConnectionPageInput
  ): CollectionConnection!
  playlist(id: ID!): Playlist
  playlists(
    filter: PlaylistFilterInput
    page: ConnectionPageInput
  ): PlaylistConnection!
  search(input: SearchInput!): SearchConnection!
  searchHints(input: SearchHintsInput!): [SearchHint!]!
  suggestions(input: SuggestionsInput!): LibraryItemConnection!
  nextUp(input: NextUpInput): EpisodeConnection!
  upcomingEpisodes(input: UpcomingEpisodesInput): EpisodeConnection!
  similarItems(itemId: ID!, page: ConnectionPageInput): LibraryItemConnection!
  instantMix(input: InstantMixInput!): LibraryItemConnection!
  people(filter: PersonFilterInput, page: ConnectionPageInput): PersonConnection!
  genres(filter: GenreFilterInput, page: ConnectionPageInput): GenreConnection!
  studios(filter: StudioFilterInput, page: ConnectionPageInput): StudioConnection!
  years(filter: YearFilterInput, page: ConnectionPageInput): YearConnection!

  devices: [Device!]!
  device(id: ID!): Device
  notificationEndpoints(deviceId: ID, userId: ID): [NotificationEndpoint!]!
  notificationPreferences(
    scope: NotificationPreferenceScopeInput!
  ): NotificationPreferences!

  playbackSession(id: ID!): PlaybackSession
  playbackSessions(filter: PlaybackSessionFilterInput): [PlaybackSession!]!
  playbackDecision(input: PlaybackDecisionInput!): PlaybackDecision!
  playbackCapabilities(deviceId: ID): [PlaybackCapability!]!

  userMediaState(itemId: ID!, userId: ID): UserMediaState!
  displayPreferences(scope: DisplayPreferenceScopeInput!): DisplayPreferences!

  metadataStatus(itemId: ID!): MetadataStatus!
  remoteMetadataCandidates(
    input: RemoteMetadataSearchInput!
  ): [RemoteMetadataCandidate!]!
  artwork(itemId: ID!): [ArtworkAsset!]!
  remoteArtworkCandidates(
    input: RemoteArtworkSearchInput!
  ): [RemoteArtworkCandidate!]!
  subtitles(itemId: ID!): [SubtitleAsset!]!
  remoteSubtitleCandidates(
    input: RemoteSubtitleSearchInput!
  ): [RemoteSubtitleCandidate!]!
  lyrics(itemId: ID!): LyricsAsset
  remoteLyricsCandidates(
    input: RemoteLyricsSearchInput!
  ): [RemoteLyricsCandidate!]!
  trickplay(itemId: ID!): TrickplayManifest
  mediaSegments(itemId: ID!): [MediaSegment!]!
  videoAttachments(itemId: ID!, mediaSourceId: ID): [VideoAttachment!]!

  plugins: [Plugin!]!
  plugin(id: ID!): Plugin
  pluginRepositories: [PluginRepository!]!

  maintenanceTasks: [MaintenanceTask!]!
  maintenanceTask(id: ID!): MaintenanceTask
  activityLog(page: ConnectionPageInput): ActivityLogConnection!
  backups: [BackupManifest!]!
  serverInfo: ServerInfo!
  serverHealth: ServerHealth!
  startupState: StartupState!
  localization: LocalizationSnapshot!
  branding: Branding!
}

type Mutation {
  signIn(input: SignInInput!): SessionAuthenticationPayload!
  bootstrapOwner(input: BootstrapOwnerInput!): SessionAuthenticationPayload!
  signInWithQuickConnect(input: QuickConnectSignInInput!): Session!
  refreshSession(input: RefreshSessionInput!): SessionAuthenticationPayload!
  signOut(sessionId: ID): Boolean!
  createUser(input: CreateUserInput!): User!
  updateUser(input: UpdateUserInput!): User!
  deleteUser(id: ID!): Boolean!
  setUserDisplayName(userId: ID!, displayName: String!): User!
  setUserRole(userId: ID!, role: AssignableRole!): User!
  setUserDisabled(userId: ID!, disabled: Boolean!): User!
  setUserPolicy(input: SetUserPolicyInput!): User!
  changeMyPassword(input: ChangeMyPasswordInput!): SessionAuthenticationPayload!
  setUserPassword(input: SetUserPasswordInput!): Boolean!
  revokeUserSessions(userId: ID!): Int!
  rotateJwtSigningKey: Boolean!
  requestPasswordReset(input: RequestPasswordResetInput!): PasswordResetRequest!
  confirmPasswordReset(input: ConfirmPasswordResetInput!): Boolean!
  createApiKey(input: CreateApiKeyInput!): ApiKey!
  revokeApiKey(id: ID!): Boolean!
  initiateQuickConnect: QuickConnectSession!
  authorizeQuickConnect(input: QuickConnectAuthorizeInput!): QuickConnectSession!

  addLibraryRoot(input: AddLibraryRootInput!): LibraryRoot!
  updateLibraryRoot(input: UpdateLibraryRootInput!): LibraryRoot!
  removeLibraryRoot(id: ID!): Boolean!
  scanLibraryRoot(id: ID!): ScanJob!
  refreshLibrary(input: RefreshLibraryInput!): LibraryRefreshJob!
  refreshLibraryItem(id: ID!): LibraryItem!
  updateLibraryItemMetadata(input: UpdateLibraryItemMetadataInput!): LibraryItem!
  deleteLibraryItem(id: ID!): Boolean!
  mergeMediaVersions(input: MergeMediaVersionsInput!): LibraryItem!
  setLibraryItemContentType(input: SetLibraryItemContentTypeInput!): LibraryItem!
  createCollection(input: CreateCollectionInput!): Collection!
  addCollectionItems(input: UpdateCollectionItemsInput!): Collection!
  removeCollectionItems(input: UpdateCollectionItemsInput!): Collection!
  createPlaylist(input: CreatePlaylistInput!): Playlist!
  updatePlaylist(input: UpdatePlaylistInput!): Playlist!
  deletePlaylist(id: ID!): Boolean!
  addPlaylistItems(input: UpdatePlaylistItemsInput!): Playlist!
  movePlaylistItem(input: MovePlaylistItemInput!): Playlist!
  removePlaylistItems(input: RemovePlaylistItemsInput!): Playlist!

  upsertDevice(input: UpsertDeviceInput!): Device!
  updateDeviceOptions(input: UpdateDeviceOptionsInput!): Device!
  removeDevice(id: ID!): Boolean!
  addSessionUser(input: AddSessionUserInput!): Session!
  removeSessionUser(input: RemoveSessionUserInput!): Session!
  logoutSession(id: ID!): Boolean!
  registerPushEndpoint(input: RegisterPushEndpointInput!): NotificationEndpoint!
  revokePushEndpoint(id: ID!): Boolean!
  updateNotificationPreferences(
    input: UpdateNotificationPreferencesInput!
  ): NotificationPreferences!

  startPlayback(input: StartPlaybackInput!): PlaybackSession!
  reportPlaybackStarted(input: ReportPlaybackStartedInput!): PlaybackSession!
  reportPlaybackProgress(input: ReportPlaybackProgressInput!): PlaybackSession!
  pingPlaybackSession(id: ID!): Boolean!
  reportPlaybackStopped(input: ReportPlaybackStoppedInput!): PlaybackSession!
  sendSessionBrowseCommand(input: SendSessionBrowseCommandInput!): Session!
  sendSessionPlayCommand(input: SendSessionPlayCommandInput!): Session!
  sendSessionPlaystateCommand(input: SendSessionPlaystateCommandInput!): Session!
  sendSessionGeneralCommand(input: SendSessionGeneralCommandInput!): Session!
  messageSession(input: MessageSessionInput!): Session!

  setFavorite(input: SetFavoriteInput!): UserMediaState!
  setRating(input: SetRatingInput!): UserMediaState!
  clearRating(input: ClearRatingInput!): UserMediaState!
  markPlayed(input: MarkPlayedInput!): UserMediaState!
  markUnplayed(input: MarkUnplayedInput!): UserMediaState!
  updateDisplayPreferences(input: UpdateDisplayPreferencesInput!): DisplayPreferences!

  applyRemoteMetadata(input: ApplyRemoteMetadataInput!): LibraryItem!
  refreshMetadata(input: RefreshMetadataInput!): MetadataStatus!
  downloadRemoteArtwork(input: DownloadRemoteArtworkInput!): ArtworkAsset!
  deleteArtwork(input: DeleteArtworkInput!): Boolean!
  reorderArtwork(input: ReorderArtworkInput!): [ArtworkAsset!]!
  downloadRemoteSubtitle(input: DownloadRemoteSubtitleInput!): SubtitleAsset!
  uploadSubtitle(input: UploadSubtitleInput!): SubtitleAsset!
  deleteSubtitle(input: DeleteSubtitleInput!): Boolean!
  downloadRemoteLyrics(input: DownloadRemoteLyricsInput!): LyricsAsset!
  uploadLyrics(input: UploadLyricsInput!): LyricsAsset!
  deleteLyrics(input: DeleteLyricsInput!): Boolean!
  generateTrickplay(input: GenerateTrickplayInput!): TrickplayManifest!
  deleteTrickplay(itemId: ID!): Boolean!

  installPlugin(input: InstallPluginInput!): PluginInstallJob!
  cancelPluginInstall(id: ID!): Boolean!
  enablePlugin(id: ID!): Plugin!
  disablePlugin(id: ID!): Plugin!
  uninstallPlugin(id: ID!): Boolean!
  updatePluginConfiguration(input: UpdatePluginConfigurationInput!): Plugin!

  runMaintenanceTask(id: ID!): MaintenanceTask!
  scheduleMaintenanceTrigger(input: ScheduleMaintenanceTriggerInput!): MaintenanceTask!
  createBackup(input: CreateBackupInput!): BackupJob!
  restoreBackup(input: RestoreBackupInput!): RestoreJob!
  updateServerConfiguration(input: UpdateServerConfigurationInput!): ServerConfiguration!
  updateBranding(input: UpdateBrandingInput!): Branding!
  completeStartup(input: CompleteStartupInput!): StartupState!
  restartServer: Boolean!
  shutdownServer: Boolean!
}

type Subscription {
  events(topics: [String!], afterSequence: Long): EventEnvelope!
  identityEvents: IdentityEvent!
  libraryEvents(filter: LibraryEventFilterInput): LibraryEvent!
  playbackEvents(filter: PlaybackEventFilterInput): PlaybackEvent!
  personalizationEvents(
    filter: PersonalizationEventFilterInput
  ): PersonalizationEvent!
  deviceEvents(filter: DeviceEventFilterInput): DeviceEvent!
  notificationEvents(
    filter: NotificationEventFilterInput
  ): NotificationEvent!
  metadataEvents(filter: MetadataEventFilterInput): MetadataEvent!
  artifactEvents(filter: ArtifactEventFilterInput): ArtifactEvent!
  pluginEvents(filter: PluginEventFilterInput): PluginEvent!
  operationEvents(filter: OperationEventFilterInput): OperationEvent!
}
```

## Core Type Families

The root schema above is the contract shape that matters most. These type families are the expected center of gravity underneath it.

### Identity and Session Types

```graphql
type Viewer {
  id: ID!
  username: String!
  displayName: String!
  policy: UserPolicy!
  access: ViewerAccess!
}

type User {
  id: ID!
  username: String!
  displayName: String!
  disabled: Boolean!
  role: Role!
  policy: UserPolicy!
}

type Session {
  id: ID!
  user: User
  device: Device!
  authentication: AuthenticationContext!
  activePlaybackSession: PlaybackSession
}

type ApiKey {
  id: ID!
  name: String!
  createdAt: DateTime!
}
```

### Library and Discovery Types

```graphql
type LibraryRoot {
  id: ID!
  name: String!
  path: String!
  kind: LibraryRootKind!
  scanState: ScanState!
}

type Library {
  id: ID!
  name: String!
  kind: LibraryKind!
  rootIds: [ID!]!
}

interface LibraryItem {
  id: ID!
  title: String!
  kind: LibraryItemKind!
  overview: String
  images: [ArtworkAsset!]!
  userState: UserMediaState
}

type SearchHint {
  id: ID!
  label: String!
  matchedTerm: String!
  itemKind: LibraryItemKind
  image: ArtworkAsset
}
```

This document is authoritative about these library rules:

- `LibraryRoot` is the operator-facing filesystem concept
- `Library`, `LibraryItem`, `Collection`, `Playlist`, and `UserView` are the user-facing media concepts
- discovery helpers such as `nextUp`, `upcomingEpisodes`, `similarItems`, `suggestions`, and `instantMix` are legitimate schema fields, not ad hoc filters bolted onto `libraryItems`

### Playback Types

```graphql
type PlaybackDecision {
  playSessionId: ID!
  result: PlaybackDecisionResult!
  capability: PlaybackCapability!
  mediaSource: MediaSource!
  transcodePlan: TranscodePlan
}

type PlaybackSession {
  id: ID!
  item: LibraryItem!
  device: Device!
  state: PlaybackState!
  playMethod: PlayMethod!
  positionMs: Long!
  startedAt: DateTime!
  updatedAt: DateTime!
}
```

This document is authoritative about these playback rules:

- playback decisions are not hidden inside streaming URLs
- playback reporting is not collapsed into generic mutation blobs
- remote-control actions on active sessions remain first-class mutations

### Personalization Types

```graphql
type UserMediaState {
  itemId: ID!
  userId: ID!
  isFavorite: Boolean!
  isPlayed: Boolean!
  playCount: Int!
  lastPlayedAt: DateTime
  playbackPositionMs: Long
  rating: Int
}

type DisplayPreferences {
  scope: DisplayPreferenceScope!
  layout: DisplayLayout!
  sort: DisplaySort!
  filters: JSON!
}
```

This document is authoritative about these personalization rules:

- shared media facts do not get mixed into per-user state
- display preferences remain separate from watch-state and favorites

### Device and Notification Types

```graphql
type Device {
  id: ID!
  name: String!
  platform: String!
  appName: String!
  appVersion: String
  capabilities: [DeviceCapability!]!
  customName: String
}

type NotificationEndpoint {
  id: ID!
  deviceId: ID!
  provider: NotificationProvider!
  status: NotificationEndpointStatus!
  lastValidatedAt: DateTime
}
```

This document is authoritative about these device rules:

- devices are durable actors
- notification delivery endpoints are not device identity
- APNS, FCM, and Web Push live under notifications, not under random string token fields

### Metadata and Artifact Types

```graphql
type MetadataStatus {
  itemId: ID!
  state: MetadataRefreshState!
  lastRefreshedAt: DateTime
  providers: [MetadataProviderStatus!]!
}

type ArtworkAsset {
  id: ID!
  itemId: ID!
  kind: ArtworkKind!
  url: String!
  width: Int
  height: Int
  provenance: AssetProvenance!
}

type SubtitleAsset {
  id: ID!
  itemId: ID!
  language: String
  format: SubtitleFormat!
  url: String!
  isExternal: Boolean!
}

type LyricsAsset {
  id: ID!
  itemId: ID!
  format: LyricsFormat!
  provenance: AssetProvenance!
}

type TrickplayManifest {
  itemId: ID!
  tileWidth: Int!
  tileHeight: Int!
  intervalMs: Int!
  playlistUrl: String!
}
```

This document is authoritative about these artifact rules:

- GraphQL describes metadata and artifact state
- HTTP carries the actual bytes
- remote search and local state stay distinct

### Plugin and Operations Types

```graphql
type Plugin {
  id: ID!
  name: String!
  version: String!
  enabled: Boolean!
  capabilities: [PluginCapability!]!
  health: PluginHealth!
}

type MaintenanceTask {
  id: ID!
  name: String!
  state: MaintenanceTaskState!
  progress: Float
}

type ActivityLogEntry {
  id: ID!
  level: ActivityLevel!
  category: String!
  message: String!
  occurredAt: DateTime!
}

type ServerInfo {
  version: String!
  serverId: ID!
  startupCompleted: Boolean!
}

type ServerHealth {
  status: ServerStatus!
  databasePath: String!
  pluginHostHealthy: Boolean!
}
```

## Subscription Model

Jellyfin's mature server ended up with many specialized websocket listeners and many polling-style admin surfaces.

Volt should be cleaner.

The authoritative subscription model is:

- one canonical raw `events` stream for power users, thin clients, operators, debugging, and replay-oriented tooling
- one small set of domain semantic streams layered on top of the same underlying event spine

That is why the schema above exposes domain event streams rather than dozens of one-off subscription fields.

Representative event shapes:

```graphql
type EventEnvelope {
  id: ID!
  topic: String!
  sequence: Long!
  occurredAt: DateTime!
  correlationId: ID
  payload: JSON!
}

union LibraryEvent =
    LibraryRootAdded
  | LibraryRootUpdated
  | LibraryRootRemoved
  | LibraryScanQueued
  | LibraryScanProgressed
  | LibraryItemUpdated
  | CollectionUpdated
  | PlaylistUpdated

union PlaybackEvent =
    PlaybackSessionStarted
  | PlaybackProgressReported
  | PlaybackSessionStopped
  | PlaybackDecisionIssued
  | SessionRemoteCommandIssued
```

This document is authoritative about these subscription rules:

- semantic subscriptions are preferred for normal application behavior
- raw `events` remains part of the permanent public contract
- semantic subscriptions are projections over the same canonical event stream, not a second push system

## What Stays Outside GraphQL

The following remain HTTP or media-endpoint concerns even in Volt's end state:

- direct media file downloads
- video and audio byte streams
- HLS manifests and segments
- subtitle stream files
- trickplay tile image files
- full image binary upload and download
- log file download

GraphQL should expose:

- asset descriptors
- playback decisions
- URLs or signed URLs where needed
- operational state
- mutation entrypoints for generating, refreshing, installing, or deleting resources

It should not become the byte transport layer.

## Explicit Design Locks

These calls should be treated as locked unless this document is intentionally revised:

1. Volt's GraphQL surface is semantic and domain-shaped, not a one-to-one mirror of Jellyfin's REST endpoints.
2. `LibraryRoot` remains separate from user-facing library and media concepts.
3. `PlaybackDecision` and `PlaybackSession` are first-class types, not hidden transport details.
4. Per-user media state and display preferences remain separate from shared media facts.
5. Devices and notifications remain separate domains.
6. Metadata and derived artifacts are first-class API concerns.
7. Plugin lifecycle and operator tooling are first-class API concerns.
8. Raw `events` remains part of the permanent public contract.
9. Live TV, DVR, IPTV, channels, and SyncPlay are not part of the authoritative Volt schema today.

## Short Version

If this whole document is compressed into one sentence:

Volt's end-state GraphQL API should cover the full media-server control plane that Jellyfin proved is real, but express it as a smaller, cleaner, semantic, subscription-heavy schema built on one canonical event spine and paired with HTTP media-delivery endpoints where bytes still belong.
