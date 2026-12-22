import XCTest
@testable import Volt

@MainActor
final class DownloadsTests: XCTestCase {
    private var folder: URL!
    private let server = URL(string: "http://volt.local:7070")!

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    }

    override func tearDown() async throws { try? FileManager.default.removeItem(at: folder) }

    private func request(_ episodes: [Int], id: Character = "a", path: String? = nil) throws -> String {
        let items: [[String: Any]] = episodes.map {
            ["url": path ?? "/media/downloads/\(String(repeating: id, count: 64))/file", "itemRef": "episode:\($0)", "title": "Episode \($0)",
             "seriesRef": "series:1", "seriesTitle": "Show", "seasonNumber": 1, "episodeNumber": $0, "durationMs": 60_000,
             "container": "mp4", "estimatedBytes": 1000, "needsPreparing": true, "positionMs": 0, "played": false]
        }
        let body: [String: Any] = ["account": "sam", "quality": "LOW", "poster": NSNull(), "items": items]
        return String(decoding: try JSONSerialization.data(withJSONObject: body), as: UTF8.self)
    }

    private func finish(_ downloads: Downloads, _ item: DownloadItem) throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try Data(count: 1000).write(to: file)
        try downloads.finish(item.id, from: file)
    }

    private func answer(_ item: DownloadItem, sent: Double?, allowed: Bool = true) throws -> String {
        let value: [String: Any] = ["itemRef": item.itemRef, "positionMs": 5000, "played": false, "updatedAtMs": 9,
                                    "allowed": allowed, "sentWatchedAtMs": sent ?? NSNull()]
        return String(decoding: try JSONSerialization.data(withJSONObject: [value]), as: UTF8.self)
    }

    func testOnlyShowsTheSignedInPersonsTitlesAndKeepsThemAcrossLaunches() throws {
        let downloads = Downloads(folder: folder)
        try downloads.start(request([2, 1]), server: server)
        XCTAssertEqual(downloads.visible, [])
        downloads.setAccount("sam")
        XCTAssertEqual(downloads.visible.map(\.title), ["Episode 1", "Episode 2"])
        try finish(downloads, downloads.visible[0])

        let again = Downloads(folder: folder)
        XCTAssertEqual(again.visible.map(\.state), [.done, .queued])
        XCTAssertEqual(again.waiting.map(\.itemRef), ["episode:2"])
        again.setAccount(nil)
        XCTAssertEqual(again.visible, [])
        XCTAssertEqual(again.waiting.count, 1)
    }

    func testThePageCanOnlyNameItsServersDownloads() throws {
        let downloads = Downloads(folder: folder)
        for path in ["http://elsewhere.example/file", "/media/downloads/../../file", "/graphql"] {
            try downloads.start(request([1], path: path), server: server)
        }
        XCTAssertEqual(downloads.items, [])
        XCTAssertThrowsError(try downloads.start("nonsense", server: server))
    }

    func testANewLinkContinuesTheSameTitle() throws {
        let downloads = Downloads(folder: folder)
        downloads.setAccount("sam")
        try downloads.start(request([1]), server: server)
        let first = downloads.visible[0]
        downloads.setState(first.id, .expired)
        XCTAssertEqual(downloads.waiting, [])
        try downloads.start(request([1], id: "b"), server: server)
        XCTAssertEqual(downloads.waiting.map(\.id), [first.id])
        XCTAssertEqual(downloads.waiting[0].url.absoluteString, "http://volt.local:7070/media/downloads/\(String(repeating: "b", count: 64))/file")
        try finish(downloads, downloads.visible[0])
        try downloads.start(request([1], id: "c"), server: server)
        XCTAssertEqual(downloads.visible[0].state, .done)
    }

    func testWatchingStaysUnsentUntilTheServerAnsweredForThatMoment() throws {
        let downloads = Downloads(folder: folder)
        downloads.setAccount("sam")
        try downloads.start(request([1]), server: server)
        try finish(downloads, downloads.visible[0])
        downloads.watched(downloads.visible[0].id, positionMs: 58_000, durationMs: 60_000)
        let item = downloads.visible[0]
        XCTAssertTrue(item.played)
        XCTAssertEqual(item.startMs, 0)

        try downloads.synced(answer(item, sent: 1))
        XCTAssertEqual(downloads.visible[0].watchedAtMs, item.watchedAtMs)
        try downloads.synced(answer(item, sent: item.watchedAtMs))
        XCTAssertNil(downloads.visible[0].watchedAtMs)
        XCTAssertEqual(downloads.visible[0].positionMs, 5000)
    }

    func testADeletedEpisodeIsRememberedUntilTheServerKnowsItWasWatched() throws {
        let downloads = Downloads(folder: folder)
        downloads.setAccount("sam")
        try downloads.start(request([1, 2]), server: server)
        for item in downloads.visible { try finish(downloads, item) }
        let watched = downloads.visible[0], other = downloads.visible[1]
        downloads.watched(watched.id, positionMs: 60_000, durationMs: 60_000)
        downloads.remove([watched.id, other.id])
        XCTAssertEqual(downloads.visible, [])
        XCTAssertFalse(FileManager.default.fileExists(atPath: downloads.file(watched).path))
        XCTAssertEqual(downloads.items.map(\.state), [.removed])
        try downloads.synced(answer(watched, sent: downloads.items[0].watchedAtMs))
        XCTAssertEqual(downloads.items, [])
    }

    func testATitleThePersonMayNoLongerSeeIsDeleted() throws {
        let downloads = Downloads(folder: folder)
        downloads.setAccount("sam")
        try downloads.start(request([1]), server: server)
        let item = downloads.visible[0]
        try finish(downloads, item)
        try downloads.synced(answer(item, sent: nil, allowed: false))
        XCTAssertEqual(downloads.items, [])
        XCTAssertFalse(FileManager.default.fileExists(atPath: downloads.file(item).path))
    }

    func testPlaybackContinuesWithTheDownloadedEpisodesOfTheShow() throws {
        let downloads = Downloads(folder: folder)
        downloads.setAccount("sam")
        try downloads.start(request([1, 2, 3, 4]), server: server)
        for index in [0, 1, 3] { try finish(downloads, downloads.visible[index]) }
        XCTAssertEqual(downloads.playable(from: downloads.visible[1].id).map(\.itemRef), ["episode:2", "episode:4"])
        XCTAssertEqual(downloads.playable(from: downloads.visible[2].id), [])
    }
}
