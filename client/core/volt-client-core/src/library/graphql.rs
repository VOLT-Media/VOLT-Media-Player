pub const LOAD_LIBRARY_ROOTS_QUERY: &str = r#"
query LoadLibraryRoots {
  libraryRoots {
    id
    name
    path
    scanJobId
  }
}
"#;

pub const ADD_LIBRARY_ROOT_MUTATION: &str = r#"
mutation AddLibraryRoot($input: AddLibraryRootInput!) {
  addLibraryRoot(input: $input) {
    id
    name
    path
    collectionType
    enabled
    scanJobId
  }
}
"#;

pub const SCAN_LIBRARY_ROOT_MUTATION: &str = r#"
mutation ScanLibraryRoot($rootId: String!) {
  scanLibraryRoot(rootId: $rootId) {
    rootId
    discoveredSources
    movedSources
    changedSources
    unavailableSources
    unchangedSources
    pendingProbeSources
  }
}
"#;

pub const LIBRARY_EVENTS_SUBSCRIPTION: &str = r#"
subscription LibraryEvents($filter: LibraryEventFilterInput) {
  libraryEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    rootId
    root {
      id
      name
      path
      collectionType
      enabled
      scanJobId
    }
    previousName
    previousPath
    previousCollectionType
    previousEnabled
    scan {
      rootId
      discoveredSources
      movedSources
      changedSources
      unavailableSources
      unchangedSources
      pendingProbeSources
    }
    sourcesProbe {
      attemptedSources
      succeededSources
      failedSources
      lastProbedSourceId
    }
    metadataResolution {
      attemptedCandidates
      resolvedMovies
      resolvedEpisodes
      failedCandidates
      smgEnrichedMovies
      smgEnrichedEpisodes
      localFallbackMovies
      localFallbackEpisodes
      providerMisses
      providerAmbiguities
      providerErrors
      batchSearchRequestsSent
      detailHydrationsSent
      lastCandidateId
    }
    subtitleArtifacts {
      attemptedTracks
      readyTracks
      failedTracks
      lastMediaSourceId
    }
    subtitleArtifactUploaded {
      itemId
      libraryRootId
      mediaSourceId
      streamIndex
    }
    subtitleArtifactDeleted {
      itemId
      libraryRootId
      mediaSourceId
      streamIndex
    }
    seekArtifacts {
      attemptedSources
      readySources
      failedSources
      lastMediaSourceId
    }
    trickplayArtifacts {
      attemptedSources
      readySources
      failedSources
      lastMediaSourceId
    }
    metadata {
      itemKind
      itemId
      seriesId
      seasonId
      libraryRootId
      title
      sortTitle
      summary
      releaseYear
      year
      seasonNumber
      episodeNumber
      airedOn
      firstAiredOn
      posterUrl
      backdropUrl
      metadataComplete
      externalRefs {
        namespace
        value
      }
      genres
    }
  }
}
"#;

pub const LIBRARY_EVENT_HISTORY_QUERY: &str = r#"
query LoadLibraryEventHistory($input: LibraryEventHistoryInputType) {
  libraryEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    rootId
    root {
      id
      name
      path
      collectionType
      enabled
      scanJobId
    }
    previousName
    previousPath
    previousCollectionType
    previousEnabled
    scan {
      rootId
      discoveredSources
      movedSources
      changedSources
      unavailableSources
      unchangedSources
      pendingProbeSources
    }
    sourcesProbe {
      attemptedSources
      succeededSources
      failedSources
      lastProbedSourceId
    }
    metadataResolution {
      attemptedCandidates
      resolvedMovies
      resolvedEpisodes
      failedCandidates
      smgEnrichedMovies
      smgEnrichedEpisodes
      localFallbackMovies
      localFallbackEpisodes
      providerMisses
      providerAmbiguities
      providerErrors
      batchSearchRequestsSent
      detailHydrationsSent
      lastCandidateId
    }
    subtitleArtifacts {
      attemptedTracks
      readyTracks
      failedTracks
      lastMediaSourceId
    }
    subtitleArtifactUploaded {
      itemId
      libraryRootId
      mediaSourceId
      streamIndex
    }
    subtitleArtifactDeleted {
      itemId
      libraryRootId
      mediaSourceId
      streamIndex
    }
    seekArtifacts {
      attemptedSources
      readySources
      failedSources
      lastMediaSourceId
    }
    trickplayArtifacts {
      attemptedSources
      readySources
      failedSources
      lastMediaSourceId
    }
    metadata {
      itemKind
      itemId
      seriesId
      seasonId
      libraryRootId
      title
      sortTitle
      summary
      releaseYear
      year
      seasonNumber
      episodeNumber
      airedOn
      firstAiredOn
      posterUrl
      backdropUrl
      metadataComplete
      externalRefs {
        namespace
        value
      }
      genres
    }
  }
}
"#;

pub const UPDATE_MOVIE_METADATA_MUTATION: &str = r#"
mutation UpdateMovieMetadata($movieId: String!, $input: UpdateMovieMetadataInput!) {
  updateMovieMetadata(movieId: $movieId, input: $input) {
    id
    libraryRootId
    title
    sortTitle
    summary
    releaseYear
    posterUrl
    backdropUrl
    runtimeMs
    status
    studio
    language
    externalRefs {
      namespace
      value
    }
    metadataEnrichmentState
    metadataProvider
    metadataEnrichedAtMs
    metadataComplete
  }
}
"#;

pub const UPDATE_SERIES_METADATA_MUTATION: &str = r#"
mutation UpdateSeriesMetadata($seriesId: String!, $input: UpdateSeriesMetadataInput!) {
  updateSeriesMetadata(seriesId: $seriesId, input: $input) {
    id
    libraryRootId
    title
    sortTitle
    summary
    year
    firstAiredOn
    posterUrl
    backdropUrl
    runtimeMs
    status
    network
    country
    language
    externalRefs {
      namespace
      value
    }
    metadataEnrichmentState
    metadataProvider
    metadataEnrichedAtMs
    metadataComplete
    seasons {
      id
      seasonNumber
      title
      episodes {
        id
      }
    }
  }
}
"#;

pub const UPDATE_SEASON_METADATA_MUTATION: &str = r#"
mutation UpdateSeasonMetadata($seasonId: String!, $input: UpdateSeasonMetadataInput!) {
  updateSeasonMetadata(seasonId: $seasonId, input: $input) {
    id
    seriesId
    seasonNumber
    title
    episodes {
      id
      episodeNumber
      title
      metadataComplete
    }
  }
}
"#;

pub const UPDATE_EPISODE_METADATA_MUTATION: &str = r#"
mutation UpdateEpisodeMetadata($episodeId: String!, $input: UpdateEpisodeMetadataInput!) {
  updateEpisodeMetadata(episodeId: $episodeId, input: $input) {
    id
    seriesId
    seasonId
    title
    episodeNumber
    summary
    runtimeMs
    airedOn
    metadataComplete
    externalRefs {
      namespace
      value
    }
    mediaSources {
      id
      libraryRootId
      ownerKind
      ownerId
      displayName
      availability
      probeStatus
    }
  }
}
"#;

pub const LOAD_LIBRARY_INGEST_CANDIDATES_QUERY: &str = r#"
query LoadLibraryIngestCandidates($rootId: String, $page: ConnectionPageInput) {
  libraryIngestCandidates(rootId: $rootId, page: $page) {
    totalCount
    nodes {
      id
      libraryRootId
      ingestStatus
      metadataStatus
      discoveredAtMs
      updatedAtMs
      unavailableAtMs
      mediaSource {
        id
        libraryRootId
        ownerKind
        ownerId
        path
        relativePath
        displayName
        fileSizeBytes
        modifiedAtMs
        sourceSignatureScheme
        sourceSignatureValue
        availability
        probeStatus
        probeError
        technicalDetails {
          durationMs
          container
          videoCodec
          videoProfile
          videoLevel
          videoBitDepth
          videoRefFrames
          videoIsInterlaced
          videoRotationDegrees
          videoSampleAspectRatio
          videoDisplayAspectRatio
          videoIsAnamorphic
          videoChromaSubsampling
          width
          height
          frameRate
          bitrateBps
          audioTracks {
            streamIndex
            codec
            language
            channels
            bitrateBps
            sampleRateHz
            bitDepth
            channelLayout
            isDefault
            title
          }
          subtitleTracks {
            streamIndex
            codec
            language
            isDefault
            isForced
            isSdh
            title
            deliveryKind
          }
        }
      }
    }
  }
}
"#;

pub const LOAD_MOVIES_QUERY: &str = r#"
query LoadMovies($page: ConnectionPageInput) {
  movies(page: $page) {
    totalCount
    nodes {
      id
      libraryRootId
      title
      releaseYear
      metadataComplete
    }
  }
}
"#;

pub const LOAD_MOVIE_QUERY: &str = r#"
query LoadMovie($id: String!) {
  movie(id: $id) {
    id
    libraryRootId
    title
    summary
    releaseYear
    metadataComplete
    mediaSources {
      id
      libraryRootId
      ownerKind
      ownerId
      path
      relativePath
      displayName
      fileSizeBytes
      modifiedAtMs
      sourceSignatureScheme
      sourceSignatureValue
      availability
      probeStatus
      probeError
      technicalDetails {
        durationMs
        container
        videoCodec
        videoProfile
        videoLevel
        videoBitDepth
        videoRefFrames
        videoIsInterlaced
        videoRotationDegrees
        videoSampleAspectRatio
        videoDisplayAspectRatio
        videoIsAnamorphic
        videoChromaSubsampling
        width
        height
        frameRate
        bitrateBps
        audioTracks {
          streamIndex
          codec
          language
          channels
          bitrateBps
          sampleRateHz
          bitDepth
          channelLayout
          isDefault
          title
        }
        subtitleTracks {
          streamIndex
          codec
          language
          isDefault
          isForced
          isSdh
          title
          deliveryKind
        }
      }
    }
  }
}
"#;

pub const LOAD_SERIES_LIST_QUERY: &str = r#"
query LoadSeriesList($page: ConnectionPageInput) {
  seriesList(page: $page) {
    totalCount
    nodes {
      id
      libraryRootId
      title
      metadataComplete
    }
  }
}
"#;

pub const LOAD_SERIES_DETAIL_QUERY: &str = r#"
query LoadSeriesDetail($id: String!) {
  seriesDetail(id: $id) {
    id
    libraryRootId
    title
    summary
    metadataComplete
    seasons {
      id
      seriesId
      seasonNumber
      title
      episodes {
        id
        seriesId
        seasonId
        title
        episodeNumber
        summary
        runtimeMs
        metadataComplete
        mediaSources {
          id
          libraryRootId
          ownerKind
          ownerId
          path
          relativePath
          displayName
          fileSizeBytes
          modifiedAtMs
          sourceSignatureScheme
          sourceSignatureValue
          availability
          probeStatus
          probeError
          technicalDetails {
            durationMs
            container
            videoCodec
            videoProfile
            videoLevel
            videoBitDepth
            videoRefFrames
            videoIsInterlaced
            videoRotationDegrees
            videoSampleAspectRatio
            videoDisplayAspectRatio
            videoIsAnamorphic
            videoChromaSubsampling
            width
            height
            frameRate
            bitrateBps
            audioTracks {
              streamIndex
              codec
              language
              channels
              bitrateBps
              sampleRateHz
              bitDepth
              channelLayout
              isDefault
              title
            }
            subtitleTracks {
              streamIndex
              codec
              language
              isDefault
              isForced
              isSdh
              title
              deliveryKind
            }
          }
        }
      }
    }
  }
}
"#;

pub const LOAD_PLAYER_LIBRARIES_QUERY: &str = r#"
query LoadPlayerLibraries {
  playerLibraries {
    id
    name
    slug
    kind
    isMusic
    collectionType
  }
}
"#;

pub const LOAD_PLAYER_HOME_QUERY: &str = r#"
query LoadPlayerHome {
  playerHome {
    libraries {
      id
      name
      slug
      kind
    }
    continueWatching {
      playableRef
      itemKind
      itemId
      libraryId
      librarySlug
      titleSlug
      seasonSlug
      title
      playableTitle
      subtitle
      posterUrl
      backdropUrl
      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
      positionMs
      runtimeMs
      updatedAtMs
      resumable
    }
    nextUp {
      playableRef
      itemKind
      itemId
      libraryId
      librarySlug
      titleSlug
      seasonSlug
      title
      playableTitle
      subtitle
      posterUrl
      backdropUrl
      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
      runtimeMs
    }
    recentRails {
      library {
        id
        name
        slug
        kind
      }
      items {
        titleRef
        titleId
        kind
        title
        titleSlug
        playableRef
        runtimeMs
        bookmark {
          itemKind
          itemId
          positionMs
          runtimeMs
          updatedAtMs
          resumable
        }
        resumeEntry {
          playableRef
          itemKind
          itemId
          libraryId
          librarySlug
          titleSlug
          seasonSlug
          title
          playableTitle
          subtitle
          posterUrl
          backdropUrl
          userData {
            itemRef
            itemKind
            itemId
            isFavorite
            personalRating
            played
            playCount
            lastPlayedAtMs
            updatedAtMs
          }
          positionMs
          runtimeMs
          updatedAtMs
          resumable
        }
        nextUpEntry {
          playableRef
          itemKind
          itemId
          libraryId
          librarySlug
          titleSlug
          seasonSlug
          title
          playableTitle
          subtitle
          posterUrl
          backdropUrl
          userData {
            itemRef
            itemKind
            itemId
            isFavorite
            personalRating
            played
            playCount
            lastPlayedAtMs
            updatedAtMs
          }
          runtimeMs
        }
        summary
        subtitle
        posterUrl
        backdropUrl
        userData {
          itemRef
          itemKind
          itemId
          isFavorite
          personalRating
          played
          playCount
          lastPlayedAtMs
          updatedAtMs
        }
      }
    }
  }
}
"#;

macro_rules! player_card_fields {
    ($extra:expr) => {
        concat!(r#"      titleRef
      titleId
      kind
      title
      titleSlug
      playableRef
      runtimeMs
      bookmark {
        itemKind
        itemId
        positionMs
        runtimeMs
        updatedAtMs
        resumable
      }
      resumeEntry {
        playableRef
        itemKind
        itemId
        libraryId
        librarySlug
        titleSlug
        seasonSlug
        title
        playableTitle
        subtitle
        posterUrl
        backdropUrl
        userData {
          itemRef
          itemKind
          itemId
          isFavorite
          personalRating
          played
          playCount
          lastPlayedAtMs
          updatedAtMs
        }
        positionMs
        runtimeMs
        updatedAtMs
        resumable
      }
      nextUpEntry {
        playableRef
        itemKind
        itemId
        libraryId
        librarySlug
        titleSlug
        seasonSlug
        title
        playableTitle
        subtitle
        posterUrl
        backdropUrl
        userData {
          itemRef
          itemKind
          itemId
          isFavorite
          personalRating
          played
          playCount
          lastPlayedAtMs
          updatedAtMs
        }
        runtimeMs
      }
      summary
      subtitle
      posterUrl
      backdropUrl
"#, $extra, r#"      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
"#)
    };
}

macro_rules! player_library_query {
    ($extra:literal, $library_extra:literal) => {
        player_library_query!($extra, $library_extra, "")
    };
    ($extra:literal, $library_extra:literal, $item_extra:literal) => {
        concat!(r#"
query LoadPlayerLibrary($slug: String!, $page: ConnectionPageInput) {
  playerLibrary(slug: $slug, page: $page) {
"#, $extra, r#"    library {
      id
      name
      slug
      kind
"#, $library_extra, r#"    }
    totalCount
    items {
"#, player_card_fields!($item_extra), r#"    }
  }
}
"#)
    };
}

pub const LOAD_PLAYER_LIBRARY_QUERY: &str = player_library_query!("", "");
pub const LOAD_WEB_PLAYER_LIBRARY_LEGACY_QUERY: &str =
    player_library_query!("    externalVideos { id title url channel thumbnailUrl }\n", "");
pub const LOAD_WEB_PLAYER_LIBRARY_QUERY: &str = player_library_query!(
    "    externalVideos { id title url channel thumbnailUrl }\n",
    "      collectionType\n",
    "      releaseDate\n"
);

/// The cards of chosen titles, in the order given.
pub const LOAD_PLAYER_LIBRARY_TITLES_QUERY: &str = concat!(
    r#"
query LoadPlayerLibraryTitles($slug: String!, $titleRefs: [String!]!) {
  playerLibraryTitles(slug: $slug, titleRefs: $titleRefs) {
"#,
    player_card_fields!("      releaseDate\n"),
    r#"  }
}
"#
);

pub const LOAD_PLAYER_SEARCH_QUERY: &str = r#"
query LoadPlayerSearch($query: String!, $page: ConnectionPageInput, $favoritesOnly: Boolean) {
  playerSearch(query: $query, page: $page, favoritesOnly: $favoritesOnly) {
    query
    totalCount
    libraries {
      library {
        id
        name
        slug
        kind
      }
      totalCount
      items {
        titleRef
        titleId
        title
        kind
        titleSlug
        playableRef
        runtimeMs
        bookmark {
          itemKind
          itemId
          positionMs
          runtimeMs
          updatedAtMs
          resumable
        }
        resumeEntry {
          playableRef
          itemKind
          itemId
          libraryId
          librarySlug
          titleSlug
          seasonSlug
          title
          playableTitle
          subtitle
          posterUrl
          backdropUrl
          userData {
            itemRef
            itemKind
            itemId
            isFavorite
            personalRating
            played
            playCount
            lastPlayedAtMs
            updatedAtMs
          }
          positionMs
          runtimeMs
          updatedAtMs
          resumable
        }
        nextUpEntry {
          playableRef
          itemKind
          itemId
          libraryId
          librarySlug
          titleSlug
          seasonSlug
          title
          playableTitle
          subtitle
          posterUrl
          backdropUrl
          userData {
            itemRef
            itemKind
            itemId
            isFavorite
            personalRating
            played
            playCount
            lastPlayedAtMs
            updatedAtMs
          }
          runtimeMs
        }
        summary
        subtitle
        posterUrl
        backdropUrl
        userData {
          itemRef
          itemKind
          itemId
          isFavorite
          personalRating
          played
          playCount
          lastPlayedAtMs
          updatedAtMs
        }
      }
    }
  }
}
"#;

pub const LOAD_PLAYER_TITLE_QUERY: &str = r#"
query LoadPlayerTitle($librarySlug: String!, $titleSlug: String!) {
  playerTitle(librarySlug: $librarySlug, titleSlug: $titleSlug) {
    library {
      id
      name
      slug
      kind
    }
    titleRef
    titleId
    kind
    title
    titleSlug
    playableRef
    runtimeMs
    mediaFeatures
    metadata
    summary
    subtitle
    posterUrl
    backdropUrl
    userData {
      itemRef
      itemKind
      itemId
      isFavorite
      personalRating
      played
      playCount
      lastPlayedAtMs
      updatedAtMs
    }
    metadataComplete
    bookmark {
      itemKind
      itemId
      positionMs
      runtimeMs
      updatedAtMs
      resumable
    }
    resumeEntry {
      playableRef
      itemKind
      itemId
      libraryId
      librarySlug
      titleSlug
      seasonSlug
      title
      playableTitle
      subtitle
      posterUrl
      backdropUrl
      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
      positionMs
      runtimeMs
      updatedAtMs
      resumable
    }
    nextUpEntry {
      playableRef
      itemKind
      itemId
      libraryId
      librarySlug
      titleSlug
      seasonSlug
      title
      playableTitle
      subtitle
      posterUrl
      backdropUrl
      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
      runtimeMs
    }
    seasons {
      seasonId
      seasonSlug
      seasonNumber
      title
      episodeCount
    }
  }
}
"#;

pub const LOAD_PLAYER_SEASON_QUERY: &str = r#"
query LoadPlayerSeason($librarySlug: String!, $titleSlug: String!, $seasonSlug: String!) {
  playerSeason(librarySlug: $librarySlug, titleSlug: $titleSlug, seasonSlug: $seasonSlug) {
    library {
      id
      name
      slug
      kind
    }
    titleRef
    titleId
    title
    titleSlug
    summary
    posterUrl
    backdropUrl
    seasonId
    seasonSlug
    seasonNumber
    seasonTitle
    resumeEntry {
      playableRef
      itemKind
      itemId
      libraryId
      librarySlug
      titleSlug
      seasonSlug
      title
      playableTitle
      subtitle
      posterUrl
      backdropUrl
      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
      positionMs
      runtimeMs
      updatedAtMs
      resumable
    }
    nextUpEntry {
      playableRef
      itemKind
      itemId
      libraryId
      librarySlug
      titleSlug
      seasonSlug
      title
      playableTitle
      subtitle
      posterUrl
      backdropUrl
      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
      runtimeMs
    }
    episodes {
      imageUrl
      episodeId
      playableRef
      title
      episodeNumber
      summary
      runtimeMs
      bookmark {
        itemKind
        itemId
        positionMs
        runtimeMs
        updatedAtMs
        resumable
      }
      userData {
        itemRef
        itemKind
        itemId
        isFavorite
        personalRating
        played
        playCount
        lastPlayedAtMs
        updatedAtMs
      }
    }
  }
}
"#;
