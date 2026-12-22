import AVFoundation
import AVKit
import Observation
import UIKit
import VideoToolbox

/// Plays a list of videos, or a TV channel, and keeps the server up to date about it.
@MainActor
@Observable
final class PlayerModel {
    enum Stage: Equatable {
        case loading(String?)
        case playing
        /// The video ended, and this one starts by itself unless someone stops it.
        case upNext(Playable)
        case failed(String)
        case finished
    }

    private(set) var stage = Stage.loading(nil)
    private(set) var cues: [SubtitleCue] = []
    /// The part people can skip right now, such as an intro.
    private(set) var segment: MediaSegment?
    private(set) var playable: Playable?
    private(set) var audioTracks: [AudioTrack] = []
    private(set) var subtitleTracks: [SubtitleTrack] = []
    private(set) var audio: Int?
    private(set) var subtitle: Int?
    private(set) var channel: LiveGuide.Channel?
    /// A short message over the video, for trouble that doesn't stop it.
    private(set) var note: String?

    /// The system's playback bar is showing, so subtitles move up out of its way.
    var showsControls = false

    let player = AVPlayer()
    var isLive: Bool { !channels.isEmpty }
    var look: PlayerPreferences { app.preferences }
    var chosenQuality: Quality { app.quality }

    private let app: AppModel
    private let client: VoltClient
    private var queue: [PlaySource] = []
    private var channels: [LiveGuide.Channel] = []

    /// Languages picked while watching carry on to the next episode, but are not saved for good.
    private var choices: PlayerPreferences
    private var session: PlaybackStart?
    private var liveSession: LiveSession?
    private var quality: Quality
    private var positionMs = 0
    private var originMs = 0
    /// False until playback has reached the place it should start. Positions before that mean nothing.
    private var settled = false
    private var segments: [MediaSegment] = []
    private var skipped: Set<MediaSegment> = []
    private var subtitleCues: [SubtitleCue] = []
    private var subtitleOffsetMs = 0
    private var recoveries = 0
    private var closed = false

    private var opening: Task<Void, Never>?
    private var subtitleLoading: Task<Void, Never>?
    private var reporting: Task<Void, Never>?
    private var tunerFreed: Task<Void, Never>?
    private var noteClearing: Task<Void, Never>?
    private var timeObserver: Any?
    private var watchers: [NSKeyValueObservation] = []
    private var itemWatcher: NSKeyValueObservation?
    private var notices: [NSObjectProtocol] = []

    init(_ show: Theater.Show, app: AppModel, client: VoltClient) {
        self.app = app
        self.client = client
        choices = app.preferences
        quality = app.quality
        switch show {
        case .videos(let sources): queue = sources
        case .channel(let channel, let all): self.channel = channel; channels = all
        }
    }

    // MARK: Opening and closing

    func begin() {
        guard opening == nil, !closed else { return }
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .moviePlayback)
        try? AVAudioSession.sharedInstance().setSupportsMultichannelContent(true)
        try? AVAudioSession.sharedInstance().setActive(true)
        timeObserver = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 10), queue: .main) { [weak self] time in
            MainActor.assumeIsolated { self?.tick(time) }
        }
        watchers = [player.observe(\.timeControlStatus) { [weak self] _, _ in Task { @MainActor in self?.report() } }]
        reporting = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(15))
                self?.report()
            }
        }
        if let channel { tune(to: channel) } else { playNextInQueue() }
    }

    func close() {
        guard !closed else { return }
        closed = true
        stop()
        reporting?.cancel()
        noteClearing?.cancel()
        if let timeObserver { player.removeTimeObserver(timeObserver) }
        timeObserver = nil
        watchers = []
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// Lets go of the current video, and tells the server where it was left.
    private func stop() {
        opening?.cancel()
        subtitleLoading?.cancel()
        clearItem()
        endSession()
        if let live = liveSession {
            liveSession = nil
            tunerFreed = Task { [client] in await client.stopLiveTv(live.id) }
        }
        subtitleCues = []
        cues = []
        segments = []
        segment = nil
        skipped = []
    }

    private func clearItem() {
        player.pause()
        player.replaceCurrentItem(with: nil)
        notices.forEach(NotificationCenter.default.removeObserver)
        notices = []
        itemWatcher = nil
        settled = false
    }

    private func endSession(at position: Int? = nil) {
        guard let session else { return }
        self.session = nil
        let position = position ?? positionMs
        // Leaving the app must not cut this short, or the place is lost.
        let background = UIApplication.shared.beginBackgroundTask()
        Task { [client, app] in
            await client.end(session: session.session.id, positionMs: position)
            app.changed()
            UIApplication.shared.endBackgroundTask(background)
        }
    }

    private func playNextInQueue() {
        guard !queue.isEmpty else { stage = .finished; return }
        let source = queue.removeFirst()
        open {
            let target: PlayTarget?
            switch source {
            case .video(let video): target = video
            case .title(let library, let slug): target = try await self.client.playTarget(library: library, title: slug)
            }
            guard let target else { throw VoltError.server(message: "There’s no video for this title on the server.", code: nil) }
            try await self.load(target)
        }
    }

    /// Runs one attempt at a time. A newer one replaces an older one.
    private func open(_ title: String? = nil, _ work: @escaping () async throws -> Void) {
        opening?.cancel()
        stage = .loading(title)
        opening = Task {
            do { try await work() } catch {
                guard !Task.isCancelled, !closed else { return }
                endSession()
                if let text = app.report(error) { stage = .failed(text) } else if !(error is CancellationError) { stage = .finished }
            }
        }
    }

    func tryAgain() {
        recoveries = 0
        if let channel { return tune(to: channel) }
        guard let playable else { return stage = .finished }
        let position = positionMs
        open(playable.displayTitle) { try await self.startStream(at: position) }
    }

    // MARK: Videos

    private func load(_ target: PlayTarget) async throws {
        guard let loaded = try await client.playable(target.playableRef) else {
            throw VoltError.server(message: "This video isn’t on the server any more.", code: nil)
        }
        try Task.checkCancellation()
        playable = loaded
        stage = .loading(loaded.displayTitle)
        quality = app.quality
        recoveries = 0
        positionMs = target.resume && loaded.bookmark?.resumable == true ? loaded.bookmark?.positionMs ?? 0 : 0
        let decision = try await client.decision(loaded.playableRef, profile: profile)
        let wanted = choices.tracks(decision)
        audio = wanted.audio
        subtitle = nil
        segments = MediaSegment.from(loaded.chapters)
        if segments.isEmpty {
            Task { [weak self, client] in
                let found = await client.segments(loaded.itemId)
                if self?.playable?.playableRef == loaded.playableRef { self?.segments = found }
            }
        }
        try await startStream(at: positionMs)
        if let track = wanted.subtitle.flatMap({ index in subtitleTracks.first { $0.streamIndex == index } }) { showSubtitles(track) }
    }

    private var profile: JSONValue {
        var fields = NativeProfile.make(.current)
        // The Apple TV HD has no HEVC decoder, and shows 1080p at most.
        if !VTIsHardwareDecodeSupported(kCMVideoCodecType_HEVC) {
            fields["supportedVideoCodecs"] = (fields["supportedVideoCodecs"] as? [[String: Any]])?.filter { $0["codec"] as? String != "hevc" }
            fields["maxWidth"] = 1920
            fields["maxHeight"] = 1080
        }
        let data = try? JSONSerialization.data(withJSONObject: fields)
        return quality.limit(data.flatMap { try? JSONDecoder().decode(JSONValue.self, from: $0) } ?? .object([:]))
    }

    /// The subtitle track the server has to draw into the picture, if that is the one on.
    private var burnedIn: Int? { subtitleTracks.first { $0.streamIndex == subtitle && $0.requiresTranscode }?.streamIndex }

    private func startStream(at position: Int) async throws {
        guard let playable else { return }
        let drawn = burnedIn
        clearItem()
        endSession(at: position)
        positionMs = position
        let start = try await client.start(playable.playableRef, profile: profile, audio: audio, subtitle: drawn, positionMs: position)
        guard !Task.isCancelled, !closed else {
            await client.end(session: start.session.id, positionMs: position)
            throw CancellationError()
        }
        session = start
        audioTracks = start.audioTracks
        subtitleTracks = start.subtitleTracks
        audio = start.session.selectedAudioTrackIndex ?? audio
        guard let path = start.path, let url = client.resolve(path) else { throw VoltError.server(message: "", code: nil) }
        if !start.isDirect { try await client.waitForStream(path) }
        originMs = start.isDirect ? 0 : start.lease.mediaTimeOriginMs ?? 0
        let item = await makeItem(url)
        try Task.checkCancellation()
        item.externalMetadata = metadata(title: playable.title, subtitle: playable.subtitle, about: playable.summary)
        item.navigationMarkerGroups = chapters(playable)
        play(item, at: max(0, position - originMs))
        Task { await addArtwork(playable.posterUrl ?? playable.backdropUrl, to: item) }
    }

    private func makeItem(_ url: URL) async -> AVPlayerItem {
        // AVPlayer fetches the video by itself, so it gets the cookie that shows it belongs to this Apple TV.
        var cookies: [HTTPCookie] = []
        if client.isOwn(url) { cookies = await client.mediaCookies() }
        return AVPlayerItem(asset: AVURLAsset(url: url, options: [AVURLAssetHTTPCookiesKey: cookies]))
    }

    private func play(_ item: AVPlayerItem, at startMs: Int) {
        let center = NotificationCenter.default
        notices = [
            center.addObserver(forName: AVPlayerItem.didPlayToEndTimeNotification, object: item, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.ended() }
            },
            center.addObserver(forName: AVPlayerItem.failedToPlayToEndTimeNotification, object: item, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.broke() }
            },
        ]
        itemWatcher = item.observe(\.status) { [weak self] item, _ in
            Task { @MainActor in
                guard let self, self.player.currentItem === item else { return }
                if item.status == .failed { self.broke() }
                guard item.status == .readyToPlay, !self.settled else { return }
                // Files keep their own subtitles too. VOLT draws them, the same as everywhere else.
                if let group = try? await item.asset.loadMediaSelectionGroup(for: .legible) { item.select(nil, in: group) }
                if startMs > 0 { await item.seek(to: CMTime(value: Int64(startMs), timescale: 1000), toleranceBefore: .zero, toleranceAfter: .zero) }
                guard self.player.currentItem === item else { return }
                self.settled = true
                self.stage = .playing
                self.player.play()
            }
        }
        player.appliesMediaSelectionCriteriaAutomatically = false
        player.replaceCurrentItem(with: item)
    }

    private func ended() {
        let runtime = playable?.runtimeMs ?? positionMs
        if isLive { return broke() }
        // A stream that stops well before the end broke off. It did not finish.
        guard positionMs >= runtime - 15_000 else { return broke() }
        endSession(at: max(runtime, positionMs))
        clearItem()
        subtitleCues = []
        cues = []
        segment = nil
        if !queue.isEmpty { return playNextInQueue() }
        guard let next = playable?.nextUpEntry?.playableRef ?? playable?.nextPlayableRef else { stage = .finished; return }
        open {
            guard let episode = try? await self.client.playable(next) else { self.stage = .finished; return }
            try Task.checkCancellation()
            self.stage = .upNext(episode)
        }
    }

    var hasNext: Bool { !isLive && (!queue.isEmpty || playable?.nextUpEntry != nil || playable?.nextPlayableRef != nil) }

    func playNext() {
        if case .upNext(let episode) = stage { return start(episode.playableRef) }
        // Skipping on during the credits means this one was watched.
        let inCredits = segment?.type == "Outro"
        if inCredits { positionMs = max(positionMs, playable?.runtimeMs ?? positionMs) }
        if !queue.isEmpty { stop(); return playNextInQueue() }
        if let next = playable?.nextUpEntry?.playableRef ?? playable?.nextPlayableRef { start(next) }
    }

    private func start(_ ref: String) {
        stop()
        open { try await self.load(PlayTarget(playableRef: ref, resume: false)) }
    }

    /// Playback broke off. Try once more in a way that is likelier to work before giving up.
    private func broke() {
        guard !closed, player.currentItem != nil else { return }
        let reason = player.currentItem?.error?.localizedDescription
        clearItem()
        recoveries += 1
        guard recoveries <= 2 else {
            endSession()
            stage = .failed(reason ?? "This video stopped working. Check your server, then try again.")
            return
        }
        if let channel { return tune(to: channel, keepCount: true) }
        // The file itself wouldn't play, so have the server convert it.
        if session?.isDirect == true { quality = .convert }
        let position = positionMs
        open(playable?.displayTitle) { try await self.startStream(at: position) }
    }

    // MARK: Channels

    func changeChannel(by step: Int) { if let next = neighbor(step) { tune(to: next) } }

    func neighbor(_ step: Int) -> LiveGuide.Channel? {
        guard channels.count > 1, let index = channels.firstIndex(where: { $0.id == channel?.id }) else { return nil }
        return channels[(index + step + channels.count) % channels.count]
    }

    private func tune(to next: LiveGuide.Channel, keepCount: Bool = false) {
        stop()
        channel = next
        if !keepCount { recoveries = 0 }
        open("\(next.number)  \(next.name)") {
            // Many tuners show one channel at a time, so the last one has to be let go first.
            await self.tunerFreed?.value
            try Task.checkCancellation()
            let live = try await self.client.startLiveTv(next.id)
            guard !Task.isCancelled, !self.closed else { return await self.client.stopLiveTv(live.id) }
            self.liveSession = live
            try await self.client.waitForStream(live.streamUrl)
            guard let url = self.client.resolve(live.streamUrl) else { throw VoltError.server(message: "", code: nil) }
            let item = await self.makeItem(url)
            try Task.checkCancellation()
            let program = next.program(at: .now)
            item.externalMetadata = self.metadata(title: program?.title ?? next.name, subtitle: "\(next.number)  \(next.name)", about: program?.description)
            self.play(item, at: 0)
        }
    }

    // MARK: While playing

    private func tick(_ time: CMTime) {
        guard settled, !isLive, time.isNumeric else { return }
        positionMs = originMs + Int(time.seconds * 1000)
        let shown = SubtitleCue.at(positionMs - subtitleOffsetMs, in: subtitleCues)
        if shown != cues { cues = shown }
        let current = segments.first { $0.startMs <= positionMs && positionMs < $0.endMs - 1000 }
        if let current, current.type == "Intro", app.preferences.skipIntrosAlways, !skipped.contains(current) { return skip(current) }
        if current != segment { segment = current }
    }

    func skip(_ segment: MediaSegment) {
        skipped.insert(segment)
        self.segment = nil
        player.seek(to: CMTime(value: Int64(segment.endMs - originMs), timescale: 1000), toleranceBefore: .zero, toleranceAfter: .zero)
    }

    private func report() {
        guard settled, let session, !closed else { return }
        let paused = player.timeControlStatus == .paused
        let position = positionMs
        Task { [weak self, client] in
            do {
                let open = try await client.report(session: session.session.id, positionMs: position, paused: paused)
                guard let self, !open, self.session?.session.id == session.session.id, !paused else { return }
                // The server closed the stream, for example during a long pause. Carry on from the same place.
                self.session = nil
                self.open(self.playable?.displayTitle) { try await self.startStream(at: self.positionMs) }
            } catch VoltError.signedOut { self?.leave(.signedOut) } catch VoltError.notApproved { self?.leave(.notApproved) } catch {
                guard let reason = (error as? VoltError)?.administratorStop, let self, self.session?.session.id == session.session.id else { return }
                self.session = nil
                self.clearItem()
                self.stage = .failed(reason)
            }
        }
    }

    private func leave(_ reason: VoltError) {
        stage = .finished
        app.report(reason)
    }

    // MARK: Choices in the player

    func chooseAudio(_ track: AudioTrack) {
        guard track.streamIndex != audio else { return }
        audio = track.streamIndex
        choices.audioLanguage = track.language
        restart()
    }

    func chooseSubtitles(_ track: SubtitleTrack?) {
        let wasDrawn = burnedIn != nil
        choices.mode = track == nil ? .off : .always
        if let language = track?.language { choices.subtitleLanguage = language }
        guard let track else {
            subtitleLoading?.cancel()
            subtitle = nil
            subtitleCues = []
            cues = []
            if wasDrawn { restart() }
            return
        }
        if track.requiresTranscode {
            subtitleLoading?.cancel()
            subtitleCues = []
            cues = []
            subtitle = track.streamIndex
            restart()
        } else {
            showSubtitles(track)
            if wasDrawn { restart() }
        }
    }

    func chooseQuality(_ choice: Quality) {
        guard choice != app.quality || quality == .convert else { return }
        app.quality = choice
        quality = choice
        restart()
    }

    private func restart() {
        let position = positionMs
        open(playable?.displayTitle) { try await self.startStream(at: position) }
    }

    private func showSubtitles(_ track: SubtitleTrack) {
        subtitleLoading?.cancel()
        subtitle = track.streamIndex
        subtitleCues = []
        cues = []
        subtitleOffsetMs = choices.offsetMs(source: session?.session.mediaSourceId, track: track.streamIndex)
        guard let path = track.deliveryUrl else { return say("These subtitles aren’t ready yet.") }
        if track.status != "READY" { say("Getting subtitles ready…") }
        subtitleLoading = Task {
            do {
                let loaded = try await client.subtitles(path)
                if !Task.isCancelled { subtitleCues = loaded }
            } catch {
                guard !Task.isCancelled else { return }
                subtitle = nil
                say("Subtitles could not be loaded.")
            }
        }
    }

    private func say(_ text: String) {
        note = text
        noteClearing?.cancel()
        noteClearing = Task {
            try? await Task.sleep(for: .seconds(4))
            if !Task.isCancelled { note = nil }
        }
    }

    // MARK: What the system's own controls show

    private func metadata(title: String, subtitle: String?, about: String?) -> [AVMetadataItem] {
        let values: [(AVMetadataIdentifier, String)] = [
            (.commonIdentifierTitle, title), (.iTunesMetadataTrackSubTitle, subtitle ?? ""), (.commonIdentifierDescription, about ?? ""),
        ]
        return values.filter { !$0.1.isEmpty }.map { Self.metadataItem($0.0, $0.1 as NSString) }
    }

    private static func metadataItem(_ identifier: AVMetadataIdentifier, _ value: NSCopying & NSObjectProtocol) -> AVMetadataItem {
        let item = AVMutableMetadataItem()
        item.identifier = identifier
        item.value = value
        item.extendedLanguageTag = "und"
        return item
    }

    private func addArtwork(_ path: String?, to item: AVPlayerItem) async {
        guard let path, let image = await ImageStore.load(path, width: 200, from: client), let data = image.jpegData(compressionQuality: 0.8) else { return }
        item.externalMetadata.append(Self.metadataItem(.commonIdentifierArtwork, data as NSData))
    }

    private func chapters(_ playable: Playable) -> [AVNavigationMarkersGroup] {
        guard playable.chapters.count > 1 else { return [] }
        let markers = playable.chapters.enumerated().map { index, chapter in
            let end = chapter.endPositionMs ?? (index + 1 < playable.chapters.count ? playable.chapters[index + 1].startPositionMs : playable.runtimeMs ?? chapter.startPositionMs)
            return AVTimedMetadataGroup(items: [Self.metadataItem(.commonIdentifierTitle, (chapter.title ?? "Chapter \(index + 1)") as NSString)],
                                        timeRange: CMTimeRange(start: CMTime(value: Int64(chapter.startPositionMs - originMs), timescale: 1000),
                                                               end: CMTime(value: Int64(max(end, chapter.startPositionMs) - originMs), timescale: 1000)))
        }
        return [AVNavigationMarkersGroup(title: nil, timedNavigationMarkers: markers)]
    }
}
