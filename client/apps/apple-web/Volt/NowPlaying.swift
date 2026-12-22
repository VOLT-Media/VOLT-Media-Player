import AVFoundation
import MediaPlayer
#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// What the page set on `navigator.mediaSession` (see native-host.ts).
struct PageMediaSession: Equatable {
    var title = ""
    var artist = ""
    var album = ""
    var artworkData: Data?
    var artworkURL: URL?
    var actions: Set<String> = []

    init() {}

    init?(json: String) {
        guard let value = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] else { return nil }
        actions = Set(value["actions"] as? [String] ?? [])
        guard let metadata = value["metadata"] as? [String: Any] else { return }
        title = metadata["title"] as? String ?? ""
        artist = metadata["artist"] as? String ?? ""
        album = metadata["album"] as? String ?? ""
        let artwork = metadata["artwork"] as? [String: Any]
        artworkData = (artwork?["data"] as? String).flatMap { Data(base64Encoded: $0) }
        artworkURL = (artwork?["url"] as? String).flatMap(URL.init(string:)).flatMap { $0.scheme == "https" ? $0 : nil }
    }
}

/// The lock screen, Control Center, media keys and headphone buttons.
@MainActor
final class NowPlaying {
    struct State: Equatable {
        var position: TimeInterval
        var duration: TimeInterval?
        var rate: Double
        var playing: Bool
        var live = false
    }

    enum Command: Equatable {
        case play, pause, toggle
        case skip(TimeInterval)
        case seek(TimeInterval)
        case page(String)
    }

    static let skipInterval: TimeInterval = 10

    var perform: ((Command) -> Void)?
    private var session = PageMediaSession()
    private var artwork: MPMediaItemArtwork?
    private var artworkTask: Task<Void, Never>?
    private var state: State?
    private var targets: [(MPRemoteCommand, Any)] = []

    func describe(_ next: PageMediaSession) {
        let artworkChanged = next.artworkData != session.artworkData || next.artworkURL != session.artworkURL
        session = next
        if artworkChanged { loadArtwork() }
        updateCommands()
        publish()
    }

    func update(_ next: State) {
        if targets.isEmpty { addCommands() }
        state = next
        publish()
    }

    func pause() {
        state?.playing = false
        publish()
    }

    func clear() {
        for (command, target) in targets { command.removeTarget(target) }
        targets = []
        artworkTask?.cancel()
        artwork = nil
        state = nil
        session = PageMediaSession()
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        MPNowPlayingInfoCenter.default().playbackState = .stopped
    }

    static func info(_ session: PageMediaSession, _ state: State) -> [String: Any] {
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: session.title.isEmpty ? "Volt" : session.title,
            MPNowPlayingInfoPropertyMediaType: MPNowPlayingInfoMediaType.video.rawValue,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: state.position,
            MPNowPlayingInfoPropertyPlaybackRate: state.playing ? state.rate : 0.0,
            MPNowPlayingInfoPropertyDefaultPlaybackRate: state.rate,
        ]
        if !session.artist.isEmpty { info[MPMediaItemPropertyArtist] = session.artist }
        if !session.album.isEmpty { info[MPMediaItemPropertyAlbumTitle] = session.album }
        if state.live { info[MPNowPlayingInfoPropertyIsLiveStream] = true }
        if let duration = state.duration { info[MPMediaItemPropertyPlaybackDuration] = duration }
        return info
    }

    private func publish() {
        guard let state else { return }
        var info = Self.info(session, state)
        if let artwork { info[MPMediaItemPropertyArtwork] = artwork }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
        MPNowPlayingInfoCenter.default().playbackState = state.playing ? .playing : .paused
    }

    private func loadArtwork() {
        artworkTask?.cancel()
        artwork = session.artworkData.flatMap(Self.makeArtwork)
        guard artwork == nil, let url = session.artworkURL else { return }
        artworkTask = Task { [weak self] in
            guard let (data, _) = try? await URLSession.shared.data(from: url), !Task.isCancelled,
                  let artwork = Self.makeArtwork(data) else { return }
            self?.artwork = artwork
            self?.publish()
        }
    }

    /// The system asks for the image on its own queue, so this must not belong to the main actor.
    private nonisolated static func makeArtwork(_ data: Data) -> MPMediaItemArtwork? {
        #if os(iOS)
        guard let image = UIImage(data: data) else { return nil }
        #else
        guard let image = NSImage(data: data) else { return nil }
        #endif
        return MPMediaItemArtwork(boundsSize: image.size) { _ in image }
    }

    private func addCommands() {
        let center = MPRemoteCommandCenter.shared()
        add(center.playCommand) { _ in .play }
        add(center.pauseCommand) { _ in .pause }
        add(center.togglePlayPauseCommand) { _ in .toggle }
        center.skipForwardCommand.preferredIntervals = [NSNumber(value: Self.skipInterval)]
        center.skipBackwardCommand.preferredIntervals = [NSNumber(value: Self.skipInterval)]
        add(center.skipForwardCommand) { .skip(($0 as? MPSkipIntervalCommandEvent)?.interval ?? Self.skipInterval) }
        add(center.skipBackwardCommand) { .skip(-(($0 as? MPSkipIntervalCommandEvent)?.interval ?? Self.skipInterval)) }
        add(center.changePlaybackPositionCommand) { ($0 as? MPChangePlaybackPositionCommandEvent).map { .seek($0.positionTime) } }
        add(center.nextTrackCommand) { _ in .page("nexttrack") }
        add(center.previousTrackCommand) { _ in .page("previoustrack") }
        updateCommands()
    }

    private func updateCommands() {
        let center = MPRemoteCommandCenter.shared()
        center.nextTrackCommand.isEnabled = session.actions.contains("nexttrack")
        center.previousTrackCommand.isEnabled = session.actions.contains("previoustrack")
    }

    private func add(_ command: MPRemoteCommand, _ make: @escaping (MPRemoteCommandEvent) -> Command?) {
        command.isEnabled = true
        let target = command.addTarget { [weak self] event in
            guard let action = make(event) else { return .commandFailed }
            Task { @MainActor in self?.perform?(action) }
            return .success
        }
        targets.append((command, target))
    }
}
