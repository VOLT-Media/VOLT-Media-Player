/// Every GraphQL document the app sends. The server limits what a TV may ask for, so its own
/// tests read this file and check each document against the schema and that list
/// (apple_tv_requests_are_valid in volt-server-api). Keep every document in triple quotes,
/// and nothing else.
enum Queries {
    // MARK: Connecting and signing in

    static let requestAuthorization = """
    mutation RequestClientAuthorization($input: ClientAuthorizationInput!) {
      requestClientAuthorization(input: $input) { state pairingCode clientToken pollAfterSeconds }
    }
    """

    static let authorizationStatus = """
    query ClientAuthorizationStatus($clientDeviceId: String!) {
      clientAuthorizationStatus(clientDeviceId: $clientDeviceId) { state pairingCode clientToken pollAfterSeconds }
    }
    """

    static let signIn = """
    mutation SignIn($input: SignInInput!) {
      signIn(input: $input) { viewer { id username displayName } accessToken refreshToken accessTokenExpiresAtMs }
    }
    """

    static let signInWithQuickConnect = """
    mutation SignInWithQuickConnect($secret: String!, $device: DeviceRegistrationInput!) {
      signInWithQuickConnect(secret: $secret, device: $device) {
        viewer { id username displayName } accessToken refreshToken accessTokenExpiresAtMs
      }
    }
    """

    static let refreshSession = """
    mutation RefreshSession($input: RefreshSessionInput!) {
      refreshSession(input: $input) { viewer { id username displayName } accessToken refreshToken accessTokenExpiresAtMs }
    }
    """

    static let signOut = """
    mutation SignOut { signOut }
    """

    // MARK: Browsing

    static let home = """
    query Home {
      playerHome {
        continueWatching { ...Resume }
        nextUp { ...NextUp }
        recentRails { library { id name slug kind } items { ...Card } }
      }
    }
    fragment Resume on ContinueWatchingEntryType {
      playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl
      positionMs runtimeMs resumable
    }
    fragment NextUp on PlayerNextUpEntryType {
      playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl runtimeMs
    }
    fragment Card on PlayerTitleCardType {
      titleRef titleId kind title titleSlug playableRef runtimeMs summary subtitle posterUrl backdropUrl
      bookmark { positionMs runtimeMs resumable }
      resumeEntry { ...Resume }
      nextUpEntry { ...NextUp }
      userData { itemRef isFavorite played }
    }
    """

    static let libraries = """
    query Libraries { playerLibraries { id name slug kind isMusic } }
    """

    static let library = """
    query Library($slug: String!, $page: ConnectionPageInput) {
      playerLibrary(slug: $slug, page: $page) {
        totalCount
        items {
          titleRef titleId kind title titleSlug playableRef runtimeMs summary subtitle posterUrl backdropUrl
          bookmark { positionMs runtimeMs resumable }
          resumeEntry {
            playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl
            positionMs runtimeMs resumable
          }
          nextUpEntry {
            playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl runtimeMs
          }
          userData { itemRef isFavorite played }
        }
      }
    }
    """

    static let search = """
    query Search($query: String!, $page: ConnectionPageInput, $favoritesOnly: Boolean) {
      playerSearch(query: $query, page: $page, favoritesOnly: $favoritesOnly) {
        totalCount
        libraries {
          library { id name slug kind }
          items {
            titleRef titleId kind title titleSlug playableRef runtimeMs summary subtitle posterUrl backdropUrl
            bookmark { positionMs runtimeMs resumable }
            resumeEntry {
              playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl
              positionMs runtimeMs resumable
            }
            nextUpEntry {
              playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl runtimeMs
            }
            userData { itemRef isFavorite played }
          }
        }
      }
    }
    """

    static let searchPeople = """
    query SearchPeople($query: String!) { searchPeople(query: $query, limit: 20) { id name photoUrl titleCount } }
    """

    static let title = """
    query Title($librarySlug: String!, $titleSlug: String!) {
      playerTitle(librarySlug: $librarySlug, titleSlug: $titleSlug) {
        library { id name slug kind }
        titleRef titleId kind title titleSlug playableRef runtimeMs mediaFeatures metadata summary subtitle posterUrl backdropUrl
        bookmark { positionMs runtimeMs resumable }
        resumeEntry {
          playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl
          positionMs runtimeMs resumable
        }
        nextUpEntry {
          playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl runtimeMs
        }
        userData { itemRef isFavorite played }
        seasons { seasonId seasonSlug seasonNumber title episodeCount }
      }
    }
    """

    static let season = """
    query Season($librarySlug: String!, $titleSlug: String!, $seasonSlug: String!) {
      playerSeason(librarySlug: $librarySlug, titleSlug: $titleSlug, seasonSlug: $seasonSlug) {
        seasonSlug seasonNumber seasonTitle
        episodes {
          episodeId playableRef title episodeNumber summary runtimeMs imageUrl
          bookmark { positionMs runtimeMs resumable }
          userData { itemRef isFavorite played }
        }
      }
    }
    """

    static let credits = """
    query Credits($itemId: String!) {
      titleCredits(itemId: $itemId) { person { id name photoUrl } kind character job position }
    }
    """

    static let person = """
    query Person($id: String!) {
      person(id: $id) {
        id name biography photoUrl
        titles { itemKind itemId title year posterUrl character job librarySlug titleSlug }
      }
    }
    """

    static let savedLists = """
    query SavedLists {
      collections { id name titles(limit: 4) { posterUrl } itemIds }
      playlists { id name titles(limit: 4) { posterUrl } itemIds }
    }
    """

    static let collection = """
    query SavedCollection($id: String!) {
      collection(id: $id) {
        id name titles { itemId kind title episodeTitle subtitle posterUrl librarySlug titleSlug playableRef }
      }
    }
    """

    static let playlist = """
    query SavedPlaylist($id: String!) {
      playlist(id: $id) {
        id name items { id itemId }
        titles { itemId kind title episodeTitle subtitle posterUrl librarySlug titleSlug playableRef }
      }
    }
    """

    static let setFavorite = """
    mutation SetFavorite($input: SetUserItemFavoriteInputType!) {
      setUserItemFavorite(input: $input) { itemRef isFavorite played }
    }
    """

    static let setPlayed = """
    mutation SetPlayed($input: SetUserItemPlayedInputType!) {
      setUserItemPlayed(input: $input) { itemRef isFavorite played }
    }
    """

    // MARK: Playing

    static let playable = """
    query Playable($playableRef: String!) {
      playableForWatch(playableRef: $playableRef) {
        playableRef itemKind itemId displayTitle title subtitle summary posterUrl backdropUrl runtimeMs
        chapters { title startPositionMs endPositionMs }
        bookmark { positionMs runtimeMs resumable }
        nextUpEntry {
          playableRef itemKind itemId librarySlug titleSlug title playableTitle subtitle posterUrl backdropUrl runtimeMs
        }
        nextPlayableRef
      }
    }
    """

    static let decision = """
    query PlaybackDecision($input: PlaybackDecisionForPlayableInputType!) {
      playbackDecisionForPlayable(input: $input) {
        recommendedMethod
        audioTracks { streamIndex codec language channels isDefault title }
        subtitleTracks { streamIndex codec language isDefault isForced isSdh title status requiresTranscode deliveryUrl }
      }
    }
    """

    static let startPlayback = """
    mutation StartPlayback($input: StartPlaybackForPlayableInputType!) {
      startPlaybackForPlayable(input: $input) {
        clientStartOffsetMs
        lease { id mediaTimeOriginMs requestedPositionMs }
        delivery { fileUrl masterManifestUrl variantManifestUrl }
        session { id mediaSourceId selectedMethod runtimeMs selectedAudioTrackIndex selectedSubtitleTrackIndex }
        audioTracks { streamIndex codec language channels isDefault title }
        subtitleTracks { streamIndex codec language isDefault isForced isSdh title status requiresTranscode deliveryUrl }
      }
    }
    """

    static let reportProgress = """
    mutation ReportProgress($input: PlaybackProgressInputType!) {
      reportPlaybackProgress(input: $input) { id activeLeaseId }
    }
    """

    static let endPlayback = """
    mutation EndPlayback($input: EndPlaybackSessionInputType!) {
      endPlaybackSession(input: $input) { id }
    }
    """

    static let preferences = """
    query Preferences($id: String!, $client: String!) {
      displayPreferences(displayPreferencesId: $id, client: $client) { customPrefs { key value } }
    }
    """

    static let savePreferences = """
    mutation SavePreferences($input: SaveDisplayPreferencesInputType!) {
      saveDisplayPreferences(input: $input) { displayPreferencesId }
    }
    """

    // MARK: Live TV

    static let liveTv = """
    query LiveTv($guide: Boolean!) { liveTv(guide: $guide, refresh: false) }
    """

    static let startLiveTv = """
    mutation StartLiveTv($id: String!) { startLiveTv(channelId: $id) }
    """

    static let stopLiveTv = """
    mutation StopLiveTv($id: String!) { stopLiveTv(sessionId: $id) }
    """
}
