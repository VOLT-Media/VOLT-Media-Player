import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// What the screens ask the server for.
extension VoltClient {
    static let pageSize = 60

    func home() async throws -> Home { try await field("playerHome", Queries.home) }

    func libraries() async throws -> [Library] { try await field("playerLibraries", Queries.libraries) }

    func library(_ slug: String, offset: Int) async throws -> LibraryPage {
        try await field("playerLibrary", Queries.library, ["slug": .string(slug), "page": Self.page(offset)])
    }

    func search(_ text: String, favoritesOnly: Bool = false, offset: Int = 0) async throws -> SearchResults {
        try await field("playerSearch", Queries.search,
                        ["query": .string(text), "page": Self.page(offset), "favoritesOnly": .bool(favoritesOnly)])
    }

    func searchPeople(_ text: String) async throws -> [PersonMatch] {
        try await field("searchPeople", Queries.searchPeople, ["query": .string(text)])
    }

    func title(library: String, title: String) async throws -> TitleDetail? {
        try await optionalField("playerTitle", Queries.title, ["librarySlug": .string(library), "titleSlug": .string(title)])
    }

    func season(library: String, title: String, season: String) async throws -> SeasonDetail? {
        try await optionalField("playerSeason", Queries.season,
                                ["librarySlug": .string(library), "titleSlug": .string(title), "seasonSlug": .string(season)])
    }

    func credits(_ itemId: String) async throws -> [Credit] {
        let credits: [Credit] = try await field("titleCredits", Queries.credits, ["itemId": .string(itemId)])
        return credits.sorted { $0.position < $1.position }
    }

    func person(_ id: String) async throws -> PersonDetail? {
        try await optionalField("person", Queries.person, ["id": .string(id)])
    }

    func savedLists() async throws -> SavedLists {
        try await graphql(Queries.savedLists, [:], signedIn: true, as: SavedLists.self)
    }

    func collection(_ id: String) async throws -> SavedListDetail? {
        try await optionalField("collection", Queries.collection, ["id": .string(id)])
    }

    func playlist(_ id: String) async throws -> SavedListDetail? {
        try await optionalField("playlist", Queries.playlist, ["id": .string(id)])
    }

    func setFavorite(_ itemRef: String, _ favorite: Bool) async throws -> UserData {
        try await field("setUserItemFavorite", Queries.setFavorite,
                        ["input": .object(["itemRef": .string(itemRef), "isFavorite": .bool(favorite)])])
    }

    func setPlayed(_ itemRef: String, _ played: Bool) async throws -> UserData {
        try await field("setUserItemPlayed", Queries.setPlayed,
                        ["input": .object(["itemRef": .string(itemRef), "played": .bool(played)])])
    }

    func liveTv(guide: Bool) async throws -> LiveGuide {
        try await field("liveTv", Queries.liveTv, ["guide": .bool(guide)])
    }

    func startLiveTv(_ channelId: String) async throws -> LiveSession {
        try await field("startLiveTv", Queries.startLiveTv, ["id": .string(channelId)])
    }

    func stopLiveTv(_ sessionId: String) async {
        _ = try? await graphql(Queries.stopLiveTv, ["id": .string(sessionId)], signedIn: true, as: [String: JSONValue].self)
    }

    private static func page(_ offset: Int) -> JSONValue { .object(["limit": .int(pageSize), "offset": .int(offset)]) }

    /// What OK plays on a card. A show nobody started has no such answer until its first episode is looked up.
    func playTarget(library: String, title slug: String) async throws -> PlayTarget? {
        guard let title = try await title(library: library, title: slug) else { return nil }
        if let target = PlayTarget(title) { return target }
        for season in title.orderedSeasons {
            let episodes = try await self.season(library: library, title: slug, season: season.seasonSlug)?.episodes ?? []
            if let episode = episodes.first(where: { $0.playableRef != nil }), let ref = episode.playableRef {
                return PlayTarget(playableRef: ref, resume: episode.bookmark?.resumable == true)
            }
        }
        return nil
    }
}

/// OK on a title plays it: where it was left, then the next episode, then the title from the start.
struct PlayTarget: Hashable {
    let playableRef: String
    let resume: Bool

    init(playableRef: String, resume: Bool) {
        self.playableRef = playableRef
        self.resume = resume
    }

    init?(playableRef: String?, bookmark: Bookmark?, resumeEntry: WatchEntry?, nextUpEntry: WatchEntry?) {
        if let resumeEntry, resumeEntry.resumable != false { self.init(playableRef: resumeEntry.playableRef, resume: true) }
        else if let playableRef, bookmark?.resumable == true { self.init(playableRef: playableRef, resume: true) }
        else if let ref = nextUpEntry?.playableRef ?? playableRef { self.init(playableRef: ref, resume: false) }
        else { return nil }
    }

    init?(_ card: TitleCard) {
        self.init(playableRef: card.playableRef, bookmark: card.bookmark, resumeEntry: card.resumeEntry, nextUpEntry: card.nextUpEntry)
    }

    init?(_ title: TitleDetail) {
        self.init(playableRef: title.playableRef, bookmark: title.bookmark, resumeEntry: title.resumeEntry, nextUpEntry: title.nextUpEntry)
    }
}
