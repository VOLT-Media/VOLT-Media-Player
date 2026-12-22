import Foundation

// The parts of the server's answers that the app shows. Field names follow the server.

struct Library: Codable, Hashable, Identifiable {
    let id: String
    let name: String
    let slug: String
    let kind: String
    var isMusic: Bool?
}

struct Bookmark: Codable, Hashable {
    let positionMs: Int
    let runtimeMs: Int?
    let resumable: Bool
}

struct UserData: Codable, Hashable {
    let itemRef: String
    var isFavorite: Bool
    var played: Bool
}

/// Something half watched, or the next episode of a show.
struct WatchEntry: Codable, Hashable, Identifiable {
    let playableRef: String
    let itemKind: String
    let itemId: String
    let librarySlug: String
    let titleSlug: String
    let title: String
    let playableTitle: String
    let subtitle: String?
    let posterUrl: String?
    let backdropUrl: String?
    let positionMs: Int?
    let runtimeMs: Int?
    let resumable: Bool?

    var id: String { playableRef }
    var progress: Double? { Self.fraction(positionMs, runtimeMs) }

    static func fraction(_ position: Int?, _ runtime: Int?) -> Double? {
        guard let position, let runtime, position > 0, runtime > 0 else { return nil }
        return min(1, Double(position) / Double(runtime))
    }
}

struct TitleCard: Codable, Hashable, Identifiable {
    let titleRef: String
    let titleId: String
    let kind: String
    let title: String
    let titleSlug: String
    let playableRef: String?
    let runtimeMs: Int?
    let summary: String?
    let subtitle: String?
    let posterUrl: String?
    let backdropUrl: String?
    let bookmark: Bookmark?
    let resumeEntry: WatchEntry?
    let nextUpEntry: WatchEntry?
    var userData: UserData?

    var id: String { titleRef }
    var progress: Double? {
        resumeEntry?.progress ?? bookmark.flatMap { $0.resumable ? WatchEntry.fraction($0.positionMs, $0.runtimeMs ?? runtimeMs) : nil }
    }
}

struct Home: Codable, Hashable {
    struct Rail: Codable, Hashable, Identifiable {
        let library: Library
        let items: [TitleCard]
        var id: String { library.id }
    }
    let continueWatching: [WatchEntry]
    let nextUp: [WatchEntry]
    let recentRails: [Rail]

    var isEmpty: Bool { continueWatching.isEmpty && nextUp.isEmpty && recentRails.allSatisfy(\.items.isEmpty) }
}

struct LibraryPage: Codable {
    let totalCount: Int
    let items: [TitleCard]
}

struct SearchResults: Codable, Hashable {
    struct Group: Codable, Hashable, Identifiable {
        let library: Library
        let items: [TitleCard]
        var id: String { library.id }
    }
    let totalCount: Int
    let libraries: [Group]
}

struct TitleDetail: Codable, Hashable {
    struct Metadata: Codable, Hashable {
        let year: Int?
        let officialRating: String?
        let combinedRating: Double?
        let genres: [String]?

        init(from decoder: Decoder) throws {
            // Free-form on the server, so one odd value must not cost the whole page.
            let values = try decoder.container(keyedBy: CodingKeys.self)
            year = try? values.decode(Int.self, forKey: .year)
            officialRating = try? values.decode(String.self, forKey: .officialRating)
            combinedRating = try? values.decode(Double.self, forKey: .combinedRating)
            genres = try? values.decode([String].self, forKey: .genres)
        }
    }
    struct Season: Codable, Hashable, Identifiable {
        let seasonId: String
        let seasonSlug: String
        let seasonNumber: Int
        let title: String?
        let episodeCount: Int
        var id: String { seasonSlug }
        var name: String { title ?? (seasonNumber == 0 ? "Specials" : "Season \(seasonNumber)") }
    }
    let library: Library
    let titleRef: String
    let titleId: String
    let kind: String
    let title: String
    let titleSlug: String
    let playableRef: String?
    let runtimeMs: Int?
    let mediaFeatures: [String]?
    let metadata: Metadata?
    let summary: String?
    let subtitle: String?
    let posterUrl: String?
    let backdropUrl: String?
    let bookmark: Bookmark?
    let resumeEntry: WatchEntry?
    let nextUpEntry: WatchEntry?
    var userData: UserData?
    let seasons: [Season]

    var isSeries: Bool { kind == "SERIES" }
    /// Specials last, as people start with season one.
    var orderedSeasons: [Season] {
        seasons.filter { $0.episodeCount > 0 }
            .sorted { ($0.seasonNumber == 0 ? 1 : 0, $0.seasonNumber) < ($1.seasonNumber == 0 ? 1 : 0, $1.seasonNumber) }
    }
}

struct SeasonDetail: Codable, Hashable {
    struct Episode: Codable, Hashable, Identifiable {
        let episodeId: String
        let playableRef: String?
        let title: String
        let episodeNumber: Int?
        let summary: String?
        let runtimeMs: Int?
        let imageUrl: String?
        let bookmark: Bookmark?
        var userData: UserData?
        var id: String { episodeId }
        var itemRef: String { userData?.itemRef ?? "episode:\(episodeId)" }
        var progress: Double? {
            bookmark.flatMap { $0.resumable ? WatchEntry.fraction($0.positionMs, $0.runtimeMs ?? runtimeMs) : nil }
        }
    }
    let seasonSlug: String
    let seasonNumber: Int
    let seasonTitle: String?
    let episodes: [Episode]
}

struct Credit: Codable, Hashable {
    struct Person: Codable, Hashable, Identifiable {
        let id: String
        let name: String
        let photoUrl: String?
    }
    let person: Person
    let kind: String
    let character: String?
    let job: String?
    let position: Int
}

struct PersonMatch: Codable, Hashable, Identifiable {
    let id: String
    let name: String
    let photoUrl: String?
    let titleCount: Int
}

struct PersonDetail: Codable, Hashable {
    struct Title: Codable, Hashable, Identifiable {
        let itemKind: String
        let itemId: String
        let title: String
        let year: Int?
        let posterUrl: String?
        let character: String?
        let job: String?
        let librarySlug: String
        let titleSlug: String
        var id: String { itemId }
    }
    let id: String
    let name: String
    let biography: String?
    let photoUrl: String?
    let titles: [Title]
}

struct SavedList: Codable, Hashable, Identifiable {
    struct Cover: Codable, Hashable { let posterUrl: String? }
    let id: String
    let name: String
    let titles: [Cover]
    let itemIds: [String]
}

struct SavedLists: Codable, Hashable {
    let collections: [SavedList]
    let playlists: [SavedList]
}

struct SavedListDetail: Codable, Hashable {
    struct Entry: Codable, Hashable { let id: String; let itemId: String }
    struct Title: Codable, Hashable {
        let itemId: String
        let kind: String
        let title: String
        let episodeTitle: String?
        let subtitle: String?
        let posterUrl: String?
        let librarySlug: String
        let titleSlug: String
        let playableRef: String?
    }
    struct Row: Hashable, Identifiable { let id: String; let title: Title }
    let id: String
    let name: String
    let items: [Entry]?
    let titles: [Title]

    /// A playlist can hold a title twice, and keeps its own order. A collection does neither.
    var rows: [Row] {
        guard let items else { return titles.map { Row(id: $0.itemId, title: $0) } }
        let known = Dictionary(titles.map { ($0.itemId, $0) }, uniquingKeysWith: { first, _ in first })
        return items.compactMap { item in known[item.itemId].map { Row(id: item.id, title: $0) } }
    }
}

struct Playable: Codable, Hashable {
    struct Chapter: Codable, Hashable {
        let title: String?
        let startPositionMs: Int
        let endPositionMs: Int?
    }
    let playableRef: String
    let itemKind: String
    let itemId: String
    let title: String
    let displayTitle: String
    let subtitle: String?
    let summary: String?
    let posterUrl: String?
    let backdropUrl: String?
    let runtimeMs: Int?
    let chapters: [Chapter]
    let bookmark: Bookmark?
    let nextUpEntry: WatchEntry?
    let nextPlayableRef: String?
}

struct AudioTrack: Codable, Hashable, Identifiable {
    let streamIndex: Int
    let codec: String?
    let language: String?
    let channels: Int?
    let isDefault: Bool
    let title: String?
    var id: Int { streamIndex }
}

struct SubtitleTrack: Codable, Hashable, Identifiable {
    let streamIndex: Int
    let codec: String?
    let language: String?
    let isDefault: Bool
    let isForced: Bool
    let isSdh: Bool
    let title: String?
    let status: String
    let requiresTranscode: Bool
    let deliveryUrl: String?
    var id: Int { streamIndex }
}

struct PlaybackDecision: Codable {
    let recommendedMethod: String
    let audioTracks: [AudioTrack]
    let subtitleTracks: [SubtitleTrack]
}

struct PlaybackStart: Codable {
    struct Lease: Codable { let id: String; let mediaTimeOriginMs: Int?; let requestedPositionMs: Int? }
    struct Delivery: Codable { let fileUrl: String?; let masterManifestUrl: String?; let variantManifestUrl: String? }
    struct Session: Codable {
        let id: String
        let mediaSourceId: String?
        let selectedMethod: String
        let runtimeMs: Int?
        let selectedAudioTrackIndex: Int?
        let selectedSubtitleTrackIndex: Int?
    }
    let clientStartOffsetMs: Int?
    let lease: Lease
    let delivery: Delivery
    let session: Session
    let audioTracks: [AudioTrack]
    let subtitleTracks: [SubtitleTrack]

    var isDirect: Bool { session.selectedMethod == "DIRECT_FILE" }
    /// The master playlist names the codecs, which AVPlayer needs for Dolby Vision and Atmos.
    /// It leaves out subtitles, which the app draws itself. The system would add a second menu for them.
    var path: String? {
        if isDirect { return delivery.fileUrl }
        guard let master = delivery.masterManifestUrl else { return delivery.variantManifestUrl }
        return master + (master.contains("?") ? "&" : "?") + "subtitles=off"
    }
}

struct LiveGuide: Codable, Hashable {
    struct Program: Codable, Hashable {
        let title: String
        let description: String?
        let startsAt: Double
        let endsAt: Double
    }
    struct Channel: Codable, Hashable, Identifiable {
        let id: String
        let name: String
        let number: String
        let group: String?
        let programs: [Program]

        func program(at date: Date) -> Program? {
            let now = date.timeIntervalSince1970 * 1000
            return programs.first { $0.startsAt <= now && now < $0.endsAt }
        }
        func next(after date: Date) -> Program? {
            let now = date.timeIntervalSince1970 * 1000
            return programs.filter { $0.startsAt > now }.min { $0.startsAt < $1.startsAt }
        }
    }
    let enabled: Bool
    let channels: [Channel]
}

struct LiveSession: Codable {
    let id: String
    let streamUrl: String
}
