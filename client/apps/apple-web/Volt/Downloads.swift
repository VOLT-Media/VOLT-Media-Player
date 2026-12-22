import Combine
import Foundation

/// A title kept on this device, or on its way here.
struct DownloadItem: Codable, Identifiable, Equatable {
    enum State: String, Codable {
        case queued, preparing, downloading, paused, done, failed
        /// The server no longer knows the link. The page asks for a new one.
        case expired
        /// Deleted here, and kept only until the server knows how far it was watched.
        case removed
    }

    var id = UUID().uuidString
    var account: String
    var itemRef: String
    var server: URL
    var path: String
    var title: String
    var seriesRef: String?
    var seriesTitle: String?
    var season: Int?
    var episode: Int?
    var container: String
    var quality: String
    var needsPreparing: Bool
    var durationMs: Double?
    var estimatedBytes: Int64
    var addedAtMs: Double
    var state = State.queued
    var message: String?
    var poster: String?
    /// How far the server is with making the file.
    var preparedPercent: Int?
    var bytes: Int64 = 0
    var totalBytes: Int64?
    var positionMs: Double = 0
    var played = false
    /// When it was last played here, until the server has been told.
    var watchedAtMs: Double?

    /// A title counts as watched from here on, as it does on the server.
    static let watched = 0.95

    var url: URL { server.appendingPathComponent(path) }

    var isActive: Bool { [.queued, .preparing, .downloading, .expired].contains(state) }

    /// 0 to 100, or nothing before the first byte.
    var percent: Int? {
        if state == .done { return 100 }
        let total = totalBytes ?? estimatedBytes
        return bytes > 0 && total > 0 ? Int(min(99, bytes * 100 / total)) : nil
    }

    /// Where to begin: the start again for something that was watched to the end.
    var startMs: Double {
        guard let durationMs, durationMs > 0 else { return positionMs }
        return positionMs >= durationMs * Self.watched ? 0 : positionMs
    }
}

/// The titles on this device and what was watched of them without the server. The list is
/// one small file; each title has its video beside it, out of reach of other apps.
@MainActor
final class Downloads: ObservableObject {
    private struct Saved: Codable {
        var account: String?
        var wifiOnly = true
        var items: [DownloadItem] = []
    }

    @Published private(set) var items: [DownloadItem] = []
    @Published private(set) var account: String?
    @Published private(set) var wifiOnly = true
    /// What the downloader has to stop, and tell the server about.
    var cancelled: ((DownloadItem) -> Void)?

    let folder: URL
    private var list: URL { folder.appendingPathComponent("downloads.json") }

    init(folder: URL) {
        self.folder = folder
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // Films don't belong in a backup, and the server still has them.
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        var excluded = folder
        try? excluded.setResourceValues(values)
        if let data = try? Data(contentsOf: list), let saved = try? JSONDecoder().decode(Saved.self, from: data) {
            (account, wifiOnly, items) = (saved.account, saved.wifiOnly, saved.items)
        }
        for index in items.indices where items[index].state == .done && !FileManager.default.fileExists(atPath: file(items[index]).path) {
            items[index].state = .failed
            items[index].message = "The file is missing. Download it again."
        }
        // The server was away when these stopped. Nobody chose that, so try again.
        for index in items.indices where items[index].state == .paused && items[index].message != nil {
            (items[index].state, items[index].message) = (.queued, nil)
        }
        removeUnusedFiles()
    }

    // MARK: Files

    func file(_ item: DownloadItem) -> URL { folder.appendingPathComponent("\(item.id).\(item.container)") }
    func resumeData(_ item: DownloadItem) -> URL { folder.appendingPathComponent("\(item.id).resume") }
    func poster(_ item: DownloadItem) -> URL? { item.poster.map { folder.appendingPathComponent($0) } }

    var freeBytes: Int64 {
        let values = try? folder.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        return values?.volumeAvailableCapacityForImportantUsage ?? 0
    }

    private func delete(_ url: URL) { try? FileManager.default.removeItem(at: url) }

    private func removeUnusedFiles() {
        let kept = items.filter { $0.state != .removed }
        let names = Set(kept.map(\.id) + kept.compactMap { $0.poster.map { ($0 as NSString).deletingPathExtension } })
        for url in (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        where url != list && url.lastPathComponent != list.lastPathComponent {
            if !names.contains(url.deletingPathExtension().lastPathComponent) { delete(url) }
        }
    }

    private func save() {
        let saved = Saved(account: account, wifiOnly: wifiOnly, items: items)
        // Readable while the device is locked, because downloads go on then.
        try? JSONEncoder().encode(saved).write(to: list, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }

    // MARK: What is shown

    /// The signed-in person's titles: films and shows by name, episodes in order.
    var visible: [DownloadItem] {
        items.filter { $0.account == account && $0.state != .removed }.sorted {
            let names = ($0.seriesTitle ?? $0.title).localizedStandardCompare($1.seriesTitle ?? $1.title)
            return names == .orderedSame ? Self.place($0) < Self.place($1) : names == .orderedAscending
        }
    }

    private static func place(_ item: DownloadItem) -> (Int, Int) { (item.season ?? -1, item.episode ?? -1) }

    /// The finished episodes of the same show from this one on, or only this film.
    func playable(from id: String) -> [DownloadItem] {
        let shown = visible
        guard let first = shown.firstIndex(where: { $0.id == id && $0.state == .done }) else { return [] }
        return [shown[first]] + shown[(first + 1)...].filter {
            $0.state == .done && $0.seriesRef != nil && $0.seriesRef == shown[first].seriesRef
        }
    }

    func item(_ id: String) -> DownloadItem? { items.first { $0.id == id } }

    /// Titles still to fetch, whoever asked for them, in the order they were asked for.
    var waiting: [DownloadItem] {
        items.filter { $0.isActive && $0.state != .expired }.sorted {
            $0.addedAtMs == $1.addedAtMs ? Self.place($0) < Self.place($1) : $0.addedAtMs < $1.addedAtMs
        }
    }

    // MARK: What the page and the screens ask for

    /// Someone else's downloads stay here, unseen, until they sign in again.
    func setAccount(_ id: String?) {
        guard id != account else { return }
        account = id
        save()
    }

    func setWifiOnly(_ value: Bool) {
        wifiOnly = value
        save()
    }

    private struct Request: Decodable {
        struct Item: Decodable {
            var url: String
            var itemRef: String
            var title: String
            var seriesRef: String?
            var seriesTitle: String?
            var seasonNumber: Int?
            var episodeNumber: Int?
            var durationMs: Double?
            var container: String
            var estimatedBytes: Double
            var needsPreparing: Bool
            var positionMs: Double
            var played: Bool
        }
        var account: String
        var quality: String
        var poster: String?
        var items: [Item]
    }

    /// Adds what the server agreed to send, or gives a title that is already here a new link.
    func start(_ json: String, server: URL) throws {
        let request = try JSONDecoder().decode(Request.self, from: Data(json.utf8))
        let poster = savePoster(request.poster)
        let now = Date().timeIntervalSince1970 * 1000
        for added in request.items {
            // The page can only name files of its own server, and never a path on this device.
            guard added.url.range(of: "^/media/downloads/[0-9a-f]{64}/file$", options: .regularExpression) != nil,
                  added.container.range(of: "^[a-z0-9]{1,8}$", options: .regularExpression) != nil else { continue }
            let known = items.firstIndex { $0.account == request.account && $0.itemRef == added.itemRef }
            if let known, items[known].state == .done { continue }
            var item = DownloadItem(
                account: request.account, itemRef: added.itemRef, server: server, path: added.url, title: added.title,
                seriesRef: added.seriesRef, seriesTitle: added.seriesTitle, season: added.seasonNumber, episode: added.episodeNumber,
                container: added.container, quality: request.quality, needsPreparing: added.needsPreparing,
                durationMs: added.durationMs, estimatedBytes: Int64(added.estimatedBytes), addedAtMs: now)
            item.poster = poster
            item.positionMs = added.positionMs
            item.played = added.played
            guard let known else { items.append(item); continue }
            let old = items[known]
            cancelled?(old)
            // Unfinished data belongs to the old link.
            delete(resumeData(old))
            item.id = old.id
            item.addedAtMs = old.state == .removed ? now : old.addedAtMs
            item.poster = poster ?? old.poster
            (item.positionMs, item.played, item.watchedAtMs) = (old.positionMs, old.played, old.watchedAtMs)
            items[known] = item
        }
        save()
    }

    func remove(_ ids: [String]) {
        for id in ids {
            guard let index = items.firstIndex(where: { $0.id == id }) else { continue }
            let item = items[index]
            if item.state != .done { cancelled?(item) }
            // An episode watched on the way and deleted at once still counts as watched.
            if item.watchedAtMs != nil { items[index].state = .removed } else { items.remove(at: index) }
        }
        removeUnusedFiles()
        save()
    }

    func remove(itemRefs: [String]) {
        remove(items.filter { $0.account == account && itemRefs.contains($0.itemRef) }.map(\.id))
    }

    // MARK: Watching

    func watched(_ id: String, positionMs: Double, durationMs: Double?) {
        change(id) {
            if let durationMs, durationMs > 0 { $0.durationMs = durationMs }
            $0.positionMs = positionMs
            if let total = $0.durationMs, total > 0, positionMs >= total * DownloadItem.watched { $0.played = true }
            $0.watchedAtMs = (Date().timeIntervalSince1970 * 1000).rounded()
        }
    }

    private struct Progress: Decodable {
        var itemRef: String
        var positionMs: Double
        var played: Bool
        var updatedAtMs: Double
        var allowed: Bool
        var sentWatchedAtMs: Double?
    }

    /// The server's answer. What was watched while it was on its way is kept for the next time.
    func synced(_ json: String) throws {
        var gone: [String] = []
        for progress in try JSONDecoder().decode([Progress].self, from: Data(json.utf8)) {
            guard let index = items.firstIndex(where: { $0.account == account && $0.itemRef == progress.itemRef }) else { continue }
            if !progress.allowed {
                items[index].watchedAtMs = nil
                gone.append(items[index].id)
                continue
            }
            guard items[index].watchedAtMs == progress.sentWatchedAtMs else { continue }
            items[index].watchedAtMs = nil
            if items[index].state == .removed {
                gone.append(items[index].id)
            } else if progress.updatedAtMs > 0 {
                items[index].positionMs = progress.positionMs
                items[index].played = progress.played
            }
        }
        remove(gone)
    }

    /// The state the page knows; see downloads.ts.
    var pageState: [String: Any] {
        ["freeBytes": freeBytes, "items": items.filter { $0.account == account }.map { item -> [String: Any] in
            ["itemRef": item.itemRef, "state": item.state.rawValue, "percent": item.percent ?? NSNull(), "quality": item.quality,
             "message": item.message ?? NSNull(), "positionMs": item.positionMs, "durationMs": item.durationMs ?? NSNull(),
             "watchedAtMs": item.watchedAtMs ?? NSNull()] as [String: Any]
        }]
    }

    // MARK: For the downloader

    func change(_ id: String, saving: Bool = true, _ change: (inout DownloadItem) -> Void) {
        guard let index = items.firstIndex(where: { $0.id == id }) else { return }
        change(&items[index])
        if saving { save() }
    }

    func setState(_ id: String, _ state: DownloadItem.State, _ message: String? = nil) {
        change(id) { ($0.state, $0.message) = (state, message) }
    }

    /// Takes the finished file over from the system, which deletes its own copy right after.
    func finish(_ id: String, from temporary: URL) throws {
        guard let item = item(id) else { return }
        let target = file(item)
        delete(target)
        try FileManager.default.moveItem(at: temporary, to: target)
        let size = (try? target.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0
        delete(resumeData(item))
        change(id) {
            ($0.state, $0.message, $0.preparedPercent) = (.done, nil, nil)
            $0.bytes = Int64(size)
            $0.totalBytes = Int64(size)
        }
    }

    private func savePoster(_ data: String?) -> String? {
        let prefix = "data:image/jpeg;base64,"
        guard let data, data.hasPrefix(prefix), let picture = Data(base64Encoded: String(data.dropFirst(prefix.count))) else { return nil }
        let name = "\(UUID().uuidString).jpg"
        return (try? picture.write(to: folder.appendingPathComponent(name))) == nil ? nil : name
    }
}
