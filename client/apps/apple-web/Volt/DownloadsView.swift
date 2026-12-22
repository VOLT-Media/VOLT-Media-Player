#if os(iOS)
import AVKit
import Combine
import SwiftUI

/// The titles on this device. It needs neither the server nor a connection.
@MainActor
struct DownloadsView: View {
    @ObservedObject var downloads = Downloader.shared.downloads
    @Environment(\.dismiss) private var dismiss
    @State private var deleting: Deletion?

    private struct Deletion {
        var name: String
        var ids: [String]
    }

    private struct Group: Identifiable {
        var id: String
        /// Empty for a film.
        var name: String
        var items: [DownloadItem]
    }

    private var groups: [Group] {
        var groups: [Group] = []
        for item in downloads.visible {
            let key = item.seriesTitle == nil ? item.id : item.seriesRef ?? item.seriesTitle!
            if groups.last?.id == key { groups[groups.count - 1].items.append(item) }
            else { groups.append(Group(id: key, name: item.seriesTitle ?? "", items: [item])) }
        }
        return groups
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Toggle("Download over Wi-Fi only", isOn: Binding(get: { downloads.wifiOnly }, set: { Downloader.shared.setWifiOnly($0) }))
                        .listRowBackground(Theme.surface)
                } footer: {
                    Text("\(size(downloads.visible.reduce(0) { $0 + $1.bytes })) used, \(size(downloads.freeBytes)) free")
                }
                if downloads.visible.isEmpty {
                    Text(downloads.account == nil ? "Connect to your server and sign in to see your downloads."
                         : "Nothing here yet. Open a film or a season in Volt and choose Download to watch it without a connection.")
                        .foregroundStyle(Theme.muted)
                        .listRowBackground(Theme.surface)
                }
                ForEach(groups) { group in
                    if group.name.isEmpty {
                        Section { rows(group.items) }
                    } else {
                        Section {
                            rows(group.items)
                        } header: {
                            HStack {
                                Text(group.name)
                                Spacer()
                                Button("Delete all") { deleting = Deletion(name: group.name, ids: group.items.map(\.id)) }
                                    .font(.footnote)
                                    .accessibilityLabel("Delete all episodes of \(group.name)")
                            }
                            .textCase(nil)
                        }
                    }
                }
            }
            .scrollContentBackground(.hidden)
            .background(Theme.background)
            .navigationTitle("Downloads")
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .confirmationDialog("Delete from this device?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                                titleVisibility: .visible, presenting: deleting) { deletion in
                Button("Delete", role: .destructive) { downloads.remove(deletion.ids) }
            } message: { deletion in
                Text(deletion.ids.count == 1 ? deletion.name : "\(deletion.ids.count) episodes of \(deletion.name)")
            }
        }
        .tint(Theme.accent)
        .preferredColorScheme(.dark)
        .onAppear { Downloader.shared.run() }
    }

    private func rows(_ items: [DownloadItem]) -> some View {
        ForEach(items) { item in
            HStack(spacing: 12) {
                Button { choose(item) } label: { DownloadRow(item: item, poster: downloads.poster(item)) }
                    .buttonStyle(.plain)
                Menu { actions(item) } label: {
                    Image(systemName: "ellipsis.circle").imageScale(.large).frame(minWidth: 44, minHeight: 44)
                }
                .accessibilityLabel("More for \(item.title)")
            }
            .listRowBackground(Theme.surface)
            .swipeActions {
                Button("Delete", role: .destructive) { downloads.remove([item.id]) }
            }
        }
    }

    private func choose(_ item: DownloadItem) {
        switch item.state {
        case .done: OfflinePlayer.shared.play(item.id)
        case .paused, .failed: Downloader.shared.resume(item.id)
        default: Downloader.shared.pause(item.id)
        }
    }

    @ViewBuilder private func actions(_ item: DownloadItem) -> some View {
        switch item.state {
        case .done:
            Button(item.startMs > 0 ? "Continue watching" : "Play") { OfflinePlayer.shared.play(item.id) }
            if item.startMs > 0 { Button("Play from the beginning") { OfflinePlayer.shared.play(item.id, fromStart: true) } }
        case .paused: Button("Resume") { Downloader.shared.resume(item.id) }
        case .failed: Button("Try again") { Downloader.shared.resume(item.id) }
        default: Button("Pause") { Downloader.shared.pause(item.id) }
        }
        Button(item.state == .done ? "Delete" : "Cancel download", role: .destructive) {
            deleting = Deletion(name: item.title, ids: [item.id])
        }
    }

    private func size(_ bytes: Int64) -> String { ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file) }
}

private struct DownloadRow: View {
    let item: DownloadItem
    let poster: URL?

    var body: some View {
        HStack(spacing: 12) {
            if item.seriesTitle == nil {
                Group {
                    if let poster, let image = UIImage(contentsOfFile: poster.path) { Image(uiImage: image).resizable().scaledToFill() }
                    else { Theme.line }
                }
                .frame(width: 48, height: 72)
                .clipShape(RoundedRectangle(cornerRadius: 6))
                .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(item.title).lineLimit(2)
                if let place { Text(place).font(.footnote).foregroundStyle(Theme.muted) }
                Text(detail).font(.footnote).foregroundStyle(item.state == .failed ? Theme.warning : Theme.muted)
                if let progress { ProgressView(value: progress) }
            }
            Spacer(minLength: 0)
        }
        .contentShape(Rectangle())
    }

    private var place: String? {
        guard let episode = item.episode else { return nil }
        return item.season.map { "Season \($0), episode \(episode)" } ?? "Episode \(episode)"
    }

    private var progress: Double? {
        switch item.state {
        case .done:
            guard let duration = item.durationMs, duration > 0, item.startMs > 0 else { return nil }
            return min(1, item.startMs / duration)
        case .preparing: return item.preparedPercent.map { Double($0) / 100 }
        case .failed: return nil
        default: return item.percent.map { Double($0) / 100 }
        }
    }

    private var detail: String {
        switch item.state {
        case .done:
            let size = ByteCountFormatter.string(fromByteCount: item.bytes, countStyle: .file)
            guard let duration = item.durationMs, duration > 0 else { return size }
            if item.played && item.startMs == 0 { return "Watched, \(size)" }
            let minutes = max(1, Int(((duration - item.startMs) / 60_000).rounded()))
            let length = minutes < 60 ? "\(minutes) min" : "\(minutes / 60) h \(minutes % 60) min"
            return item.startMs > 0 ? "\(length) left, \(size)" : "\(length), \(size)"
        case .preparing: return item.preparedPercent.map { "Server is preparing it, \($0)%" } ?? "Waiting for the server"
        case .downloading: return "Downloading, \(item.percent ?? 0)%"
        case .paused: return item.message ?? "Paused"
        default: return item.message ?? "Waiting to download"
        }
    }
}

/// Plays a downloaded title in the system's player, then the downloaded episodes after it,
/// and remembers how far it got until the server can be told.
@MainActor
final class OfflinePlayer: NSObject, AVPlayerViewControllerDelegate {
    static let shared = OfflinePlayer()

    private let downloads = Downloader.shared.downloads
    private let nowPlaying = NowPlaying()
    private var controller: AVPlayerViewController?
    private var player: AVPlayer?
    private var queue: [DownloadItem] = []
    private var index = 0
    /// Whether the current title has really been playing, so that a glance changes nothing.
    private var started = false
    private var savedAt = Date.distantPast
    private var ticks: Any?
    private var observers: Set<AnyCancellable> = []
    private var itemObservers: Set<AnyCancellable> = []

    func play(_ id: String, fromStart: Bool = false) {
        end()
        queue = downloads.playable(from: id)
        guard !queue.isEmpty, let top = Self.topController() else { return }
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .moviePlayback)
        try? session.setActive(true)
        let player = AVPlayer()
        player.audiovisualBackgroundPlaybackPolicy = .continuesIfPossible
        let controller = AVPlayerViewController()
        controller.player = player
        controller.delegate = self
        controller.allowsPictureInPicturePlayback = false
        // The page's player and this one share the lock-screen controls, which also offer the next episode.
        controller.updatesNowPlayingInfoCenter = false
        (self.player, self.controller) = (player, controller)
        nowPlaying.perform = { [weak self] command in self?.perform(command) }
        player.publisher(for: \.timeControlStatus).dropFirst().receive(on: DispatchQueue.main).sink { [weak self] status in
            MainActor.assumeIsolated {
                if status == .playing { self?.started = true } else if status == .paused { self?.save() }
                self?.publish()
            }
        }.store(in: &observers)
        NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification).sink { [weak self] _ in
            MainActor.assumeIsolated { self?.save() }
        }.store(in: &observers)
        ticks = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 1), queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        load(0, fromStart: fromStart)
        top.present(controller, animated: true)
    }

    private static func topController() -> UIViewController? {
        let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
        var top = (windows.first(where: \.isKeyWindow) ?? windows.first)?.rootViewController
        while let next = top?.presentedViewController, !next.isBeingDismissed { top = next }
        return top
    }

    private func load(_ next: Int, fromStart: Bool = false) {
        guard let player, queue.indices.contains(next) else { return }
        index = next
        started = false
        itemObservers = []
        // It may have been watched further since the queue was made.
        let title = downloads.item(queue[next].id) ?? queue[next]
        let item = AVPlayerItem(url: downloads.file(title))
        item.externalMetadata = [
            Self.metadata(.commonIdentifierTitle, title.title),
            title.seriesTitle.map { Self.metadata(.iTunesMetadataTrackSubTitle, $0) },
        ].compactMap { $0 }
        NotificationCenter.default.publisher(for: AVPlayerItem.didPlayToEndTimeNotification, object: item)
            .receive(on: DispatchQueue.main).sink { [weak self] _ in MainActor.assumeIsolated { self?.finished() } }.store(in: &itemObservers)
        item.publisher(for: \.status).receive(on: DispatchQueue.main).sink { [weak self] status in
            MainActor.assumeIsolated { if status == .failed { self?.failed(item.error) } else { self?.publish() } }
        }.store(in: &itemObservers)
        let start = fromStart ? 0 : title.startMs
        if start > 0 {
            item.seek(to: CMTime(value: CMTimeValue(start), timescale: 1000), toleranceBefore: .zero, toleranceAfter: .zero, completionHandler: nil)
        }
        player.replaceCurrentItem(with: item)
        player.play()

        var about = PageMediaSession()
        about.title = title.title
        about.artist = title.seriesTitle ?? "Volt"
        about.artworkData = downloads.poster(title).flatMap { try? Data(contentsOf: $0) }
        about.actions = Set((next + 1 < queue.count ? ["nexttrack"] : []) + (next > 0 ? ["previoustrack"] : []))
        nowPlaying.describe(about)
    }

    private static func metadata(_ identifier: AVMetadataIdentifier, _ value: String) -> AVMetadataItem {
        let item = AVMutableMetadataItem()
        item.identifier = identifier
        item.value = value as NSString
        item.extendedLanguageTag = "und"
        return item
    }

    private var positionMs: Double {
        let seconds = player?.currentTime().seconds ?? 0
        return seconds.isFinite ? max(0, seconds * 1000) : 0
    }

    private var durationMs: Double? {
        guard let seconds = player?.currentItem?.duration.seconds, seconds.isFinite, seconds > 0 else { return nil }
        return seconds * 1000
    }

    private func tick() {
        // The system's own close button and swipe tell nobody but the delegate, and not always.
        if let controller, controller.presentingViewController == nil, controller.viewIfLoaded?.window == nil,
           UIApplication.shared.applicationState == .active, started { return end() }
        if Date().timeIntervalSince(savedAt) >= 10, player?.timeControlStatus == .playing { save() }
    }

    private func save() {
        guard started, queue.indices.contains(index) else { return }
        savedAt = Date()
        downloads.watched(queue[index].id, positionMs: positionMs.rounded(), durationMs: durationMs?.rounded())
    }

    private func publish() {
        guard let player, player.currentItem?.status == .readyToPlay else { return }
        nowPlaying.update(.init(position: positionMs / 1000, duration: durationMs.map { $0 / 1000 }, rate: 1,
                                playing: player.timeControlStatus == .playing))
    }

    private func finished() {
        if let durationMs, queue.indices.contains(index) {
            downloads.watched(queue[index].id, positionMs: durationMs.rounded(), durationMs: durationMs.rounded())
        }
        started = false
        if index + 1 < queue.count { load(index + 1) } else { close() }
    }

    private func failed(_ error: Error?) {
        NSLog("Volt: a downloaded title can't be played: %@", error?.localizedDescription ?? "")
        guard let controller else { return }
        let alert = UIAlertController(title: "This title can’t be played",
                                      message: "Delete it and download it again, in another quality if there is one.", preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Close", style: .default) { [weak self] _ in self?.close() })
        controller.present(alert, animated: true)
    }

    private func perform(_ command: NowPlaying.Command) {
        guard let player else { return }
        func seek(_ seconds: TimeInterval) {
            player.seek(to: CMTime(seconds: max(0, seconds), preferredTimescale: 1000)) { [weak self] _ in Task { @MainActor in self?.publish() } }
        }
        switch command {
        case .play: player.play()
        case .pause: player.pause()
        case .toggle: if player.timeControlStatus == .paused { player.play() } else { player.pause() }
        case .skip(let seconds): seek(positionMs / 1000 + seconds)
        case .seek(let seconds): seek(seconds)
        case .page(let action): save(); load(index + (action == "nexttrack" ? 1 : -1))
        }
    }

    func close() {
        let shown = controller
        end()
        shown?.dismiss(animated: true)
    }

    private func end() {
        guard let player else { return }
        save()
        if let ticks { player.removeTimeObserver(ticks) }
        ticks = nil
        observers = []
        itemObservers = []
        player.pause()
        player.replaceCurrentItem(with: nil)
        controller?.player = nil
        (self.player, controller, started, queue) = (nil, nil, false, [])
        nowPlaying.clear()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    nonisolated func playerViewController(_ controller: AVPlayerViewController,
                                          willEndFullScreenPresentationWithAnimationCoordinator coordinator: UIViewControllerTransitionCoordinator) {
        // A swipe that is let go again leaves the player open.
        coordinator.animate(alongsideTransition: nil) { context in
            guard !context.isCancelled else { return }
            Task { @MainActor in OfflinePlayer.shared.end() }
        }
    }
}
#endif
