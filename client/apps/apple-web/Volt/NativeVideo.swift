import AVFoundation
import AVKit
import Combine
import WebKit

#if os(iOS)
import UIKit
typealias PlatformView = UIView
#else
import AppKit
typealias PlatformView = NSView
#endif

/// Shows the video beneath the page.
final class PlayerSurface: PlatformView {
    #if os(iOS)
    override class var layerClass: AnyClass { AVPlayerLayer.self }
    var playerLayer: AVPlayerLayer { layer as! AVPlayerLayer }
    #else
    let playerLayer = AVPlayerLayer()
    override init(frame: NSRect) {
        super.init(frame: frame)
        layer = playerLayer
        wantsLayer = true
    }
    required init?(coder: NSCoder) { fatalError("PlayerSurface is created in code") }
    #endif

    private var routePicker: AVRoutePickerView?

    /// The system's list of AirPlay screens only opens from its own button, so press that one
    /// for the page. It sits unseen where the list should point.
    func showRoutePicker(for player: AVPlayer) {
        let picker = routePicker ?? AVRoutePickerView()
        if routePicker == nil {
            routePicker = picker
            addSubview(picker)
        }
        picker.frame = CGRect(x: bounds.midX, y: bounds.midY, width: 1, height: 1)
        #if os(iOS)
        picker.alpha = 0.02
        picker.prioritizesVideoDevices = true
        picker.subviews.lazy.compactMap { $0 as? UIButton }.first?.sendActions(for: .touchUpInside)
        #else
        picker.alphaValue = 0.02
        picker.player = player
        picker.subviews.lazy.compactMap { $0 as? NSButton }.first?.performClick(nil)
        #endif
    }
}

/// A native AVPlayer that the shared web player drives through a JavaScript bridge, the
/// same one the Android apps provide (native-video.ts). The page keeps drawing its own
/// controls on top. Playback continues in the background, with lock-screen controls.
@MainActor
final class NativeVideo: NSObject, ObservableObject {
    static let handlerName = "voltNative"

    @Published private(set) var isActive = false
    @Published private(set) var isFullscreen = false
    #if os(iOS)
    /// Both exist only between two titles in the background, the second until the next one plays.
    private var nextTitle: Task<Void, Never>?
    private var backgroundTask = UIBackgroundTaskIdentifier.invalid
    #endif

    let surface = PlayerSurface()
    /// Only this server's page may use the player, and only for this server's media.
    var isServerPage: (URL) -> Bool = { _ in false }

    private weak var webView: WKWebView?
    private let player = AVPlayer()
    private let nowPlaying = NowPlaying()
    private var pictureInPicture: AVPictureInPictureController?
    /// Looking for AirPlay screens costs power, so it only runs while a title is open.
    private let routes = AVRouteDetector()
    private var generation = 0
    private var loading: Task<Void, Never>?
    private var itemObservers: Set<AnyCancellable> = []
    private var observers: Set<AnyCancellable> = []
    private var timeObserver: Any?
    private var wantsPlay = false
    private var ready = false
    private var ended = false
    private var isBroadcast = false
    private var seeking = false
    /// Counts jumps, so that only the newest one reports.
    private var seeks = 0
    private var rate: Float = 1

    override init() {
        super.init()
        player.audiovisualBackgroundPlaybackPolicy = .continuesIfPossible
        player.appliesMediaSelectionCriteriaAutomatically = false
        player.allowsExternalPlayback = true
        surface.playerLayer.player = player
        surface.playerLayer.videoGravity = .resizeAspect
        surface.playerLayer.backgroundColor = CGColor(gray: 0, alpha: 1)
        #if os(iOS)
        for name in [AVAudioSession.mediaServicesWereResetNotification, AVAudioSession.mediaServicesWereLostNotification] {
            NotificationCenter.default.publisher(for: name).receive(on: DispatchQueue.main)
                .sink { [weak self] note in MainActor.assumeIsolated { self?.trace(note.name.rawValue) } }.store(in: &observers)
        }
        #endif
        nowPlaying.perform = { [weak self] command in self?.perform(command) }
        player.publisher(for: \.timeControlStatus).dropFirst().receive(on: DispatchQueue.main)
            .sink { [weak self] status in MainActor.assumeIsolated { self?.timeControlChanged(status) } }
            .store(in: &observers)
        player.publisher(for: \.isExternalPlaybackActive).dropFirst().receive(on: DispatchQueue.main)
            .sink { [weak self] _ in MainActor.assumeIsolated { self?.airPlayChanged() } }
            .store(in: &observers)
        NotificationCenter.default.publisher(for: .AVRouteDetectorMultipleRoutesDetectedDidChange, object: routes)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in MainActor.assumeIsolated { self?.airPlayChanged() } }
            .store(in: &observers)
        observeSystem()
    }

    // MARK: Page bridge

    static func features(pictureInPicture: Bool) -> [String: Any] {
        // WebKit publishes the page's own audio itself, so pageMedia stays off.
        ["mediaSession": true, "pageMedia": false, "fullscreen": true,
         "pictureInPicture": pictureInPicture, "volume": true, "airPlay": true]
    }

    static func bridgeScript(_ capabilities: NativeProfile.Capabilities) -> String {
        let profile = quoted(json(NativeProfile.make(capabilities)))
        let provided = quoted(json(features(pictureInPicture: capabilities.pictureInPicture)))
        return """
        (() => {
          const post = (...message) => window.webkit.messageHandlers.\(handlerName).postMessage(message);
          const bridge = { profile: () => \(profile), features: () => \(provided) };
          for (const name of ["load", "play", "pause", "seek", "setRate", "stop", "setMediaSession",
            "setFullscreen", "setPictureInPicture", "setVolume", "showAirPlayPicker"]) bridge[name] = (...values) => post(name, ...values);
          Object.defineProperty(window, "VoltNativeVideo", { value: Object.freeze(bridge) });
        })();
        """
    }

    func attach(to webView: WKWebView) {
        self.webView = webView
    }

    /// WKUserContentController keeps its handlers alive, so it only gets a weak link.
    final class MessageRelay: NSObject, WKScriptMessageHandler {
        weak var target: NativeVideo?
        init(_ target: NativeVideo) { self.target = target }
        func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
            MainActor.assumeIsolated {
                guard message.frameInfo.isMainFrame, let target,
                      let page = message.frameInfo.request.url ?? message.webView?.url, target.isServerPage(page),
                      let values = message.body as? [Any], let name = values.first as? String else { return }
                target.receive(name, Array(values.dropFirst()))
            }
        }
    }

    func receive(_ name: String, _ values: [Any]) {
        func number(_ index: Int) -> Double? {
            guard values.indices.contains(index), let value = (values[index] as? NSNumber)?.doubleValue, value.isFinite else { return nil }
            return value
        }
        func flag(_ index: Int) -> Bool { values.indices.contains(index) && (values[index] as? Bool) == true }
        switch name {
        case "load":
            guard let text = values.first as? String, let url = URL(string: text), isServerPage(url) else { return }
            load(url, startMs: number(1) ?? 0, audioOrdinal: number(2).map { Int($0) } ?? -1)
        case "play": play()
        case "pause": pause()
        case "seek": if let position = number(0) { seek(toMs: position) }
        case "setRate": if let value = number(0), value > 0 { setRate(Float(value)) }
        case "stop": stop()
        case "setMediaSession":
            if isActive, let text = values.first as? String, let session = PageMediaSession(json: text) { nowPlaying.describe(session) }
        case "setFullscreen": setFullscreen(flag(0))
        case "setPictureInPicture": setPictureInPicture(flag(0))
        case "setVolume":
            if let level = number(0) { player.volume = Float(min(1, max(0, level))) }
            player.isMuted = flag(1)
        case "showAirPlayPicker": if isActive { surface.showRoutePicker(for: player) }
        default: break
        }
    }

    // MARK: Playback

    /// A negative start joins a broadcast where it is now.
    private func load(_ url: URL, startMs: Double, audioOrdinal: Int) {
        reset()
        isBroadcast = startMs < 0
        #if os(iOS)
        nextTitle?.cancel()
        nextTitle = nil
        #endif
        let current = generation
        isActive = true
        setPageTransparent(true)
        activateAudio()
        routes.isRouteDetectionEnabled = true
        preparePictureInPicture()
        loading = Task { [weak self] in
            guard let self, let store = self.webView?.configuration.websiteDataStore.httpCookieStore else { return }
            let cookies = await store.allCookies().filter { Self.cookie($0, matches: url) }
            guard current == self.generation else { return }
            let asset = AVURLAsset(url: url, options: [AVURLAssetHTTPCookiesKey: cookies])
            let item = AVPlayerItem(asset: asset)
            self.observe(item, startMs: startMs, audioOrdinal: audioOrdinal, generation: current)
            // Asking before the item loads avoids fetching the beginning of the film first.
            if startMs > 0 { item.seek(to: Self.time(startMs), toleranceBefore: .zero, toleranceAfter: .zero, completionHandler: nil) }
            self.player.replaceCurrentItem(with: item)
            self.trace("item set")
            for turn in 0..<30 {
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                guard current == self.generation, !self.ready else { return }
                self.trace("waiting \(turn)")
                if turn == 8 {
                    // Does a second player open what this one can't?
                    let item = AVPlayerItem(asset: AVURLAsset(url: url, options: [AVURLAssetHTTPCookiesKey: cookies]))
                    self.probe = AVPlayer(playerItem: item)
                }
                if turn > 8, let item = self.probe?.currentItem {
                    self.emit("trace", ["message": "second player: item=\(item.status.rawValue) loaded=\(item.loadedTimeRanges.count) error=\(String(describing: item.error))"])
                }
            }
        }
    }

    private func observe(_ item: AVPlayerItem, startMs: Double, audioOrdinal: Int, generation current: Int) {
        item.publisher(for: \.status).receive(on: DispatchQueue.main).sink { [weak self] status in
            MainActor.assumeIsolated {
                guard let self, current == self.generation else { return }
                if status == .readyToPlay {
                    Task { await self.becomeReady(item, startMs: startMs, audioOrdinal: audioOrdinal, generation: current) }
                } else if status == .failed { self.fail(item.error) }
            }
        }.store(in: &itemObservers)
        item.publisher(for: \.presentationSize).dropFirst().receive(on: DispatchQueue.main).sink { [weak self] _ in
            MainActor.assumeIsolated { if current == self?.generation { self?.emit("resize") } }
        }.store(in: &itemObservers)
        let center = NotificationCenter.default
        center.publisher(for: AVPlayerItem.didPlayToEndTimeNotification, object: item).receive(on: DispatchQueue.main).sink { [weak self] _ in
            MainActor.assumeIsolated { if current == self?.generation { self?.finish() } }
        }.store(in: &itemObservers)
        center.publisher(for: AVPlayerItem.failedToPlayToEndTimeNotification, object: item).receive(on: DispatchQueue.main).sink { [weak self] note in
            MainActor.assumeIsolated {
                if current == self?.generation { self?.fail(note.userInfo?[AVPlayerItemFailedToPlayToEndTimeErrorKey] as? Error) }
            }
        }.store(in: &itemObservers)
        timeObserver = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 4), queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, current == self.generation, self.ready, !self.seeking else { return }
                self.emit("timeupdate")
            }
        }
    }

    // TEMPORARY
    private var probe: AVPlayer?
    private func trace(_ step: String) {
        let item = player.currentItem
        let access = item?.accessLog()?.events.last.map { "\($0.numberOfMediaRequests) requests \($0.numberOfBytesTransferred) bytes" } ?? "none"
        let errors = item?.errorLog()?.events.map { "\($0.errorStatusCode) \($0.errorDomain) \($0.errorComment ?? "")" }.joined(separator: "; ") ?? "none"
        emit("trace", ["message": "\(step): item=\(item?.status.rawValue ?? -1) player=\(player.status.rawValue) control=\(player.timeControlStatus.rawValue) why=\(player.reasonForWaitingToPlay?.rawValue ?? "-") rate=\(player.rate) duration=\(item?.duration.seconds ?? -1) loaded=\(item?.loadedTimeRanges.count ?? -1) seekable=\(item?.seekableTimeRanges.count ?? -1) likely=\(item?.isPlaybackLikelyToKeepUp ?? false) tracks=\(item?.tracks.count ?? -1) access=\(access) errors=\(errors) error=\(String(describing: item?.error)) app=\(UIApplicationState())"])
    }
    private func UIApplicationState() -> String {
        #if os(iOS)
        return "\(UIApplication.shared.applicationState.rawValue)"
        #else
        return "-"
        #endif
    }

    private func becomeReady(_ item: AVPlayerItem, startMs: Double, audioOrdinal: Int, generation current: Int) async {
        guard !ready else { return }
        trace("ready to play")
        defer { trace("became ready \(ready)") }
        // The page draws subtitles, and picks the audio track by its place in the file.
        if let subtitles = try? await item.asset.loadMediaSelectionGroup(for: .legible) { item.select(nil, in: subtitles) }
        if audioOrdinal >= 0, let audio = try? await item.asset.loadMediaSelectionGroup(for: .audible),
           audio.options.indices.contains(audioOrdinal) {
            item.select(audio.options[audioOrdinal], in: audio)
        }
        guard current == generation, !ready else { return }
        if startMs > 0, abs(positionMs - startMs) > 500 {
            _ = await player.seek(to: Self.time(startMs), toleranceBefore: .zero, toleranceAfter: .zero)
            guard current == generation else { return }
        }
        ready = true
        emit("loadedmetadata")
        emit("canplay")
        airPlayChanged()
        if wantsPlay { startPlayer() }
        publishState()
    }

    private func play() {
        guard isActive else { return }
        if !wantsPlay { wantsPlay = true; emit("play") }
        if ready { startPlayer() }
        publishState()
    }

    private func startPlayer() {
        ended = false
        // Paused until the server dropped that part of the broadcast: catch up with it.
        if let range = liveRangeMs, positionMs < range.lowerBound { jump(to: .positiveInfinity) }
        activateAudio()
        player.defaultRate = rate
        player.play()
        #if os(iOS)
        stopWaiting()
        #endif
    }

    private func pause() {
        guard isActive else { return }
        let changed = wantsPlay
        wantsPlay = false
        player.pause()
        if changed { emit("pause") }
        publishState()
    }

    private func seek(toMs target: Double) {
        guard isActive, player.currentItem != nil else { return }
        ended = false
        let limits = liveRangeMs ?? 0...max(0, durationMs ?? .greatestFiniteMagnitude)
        jump(to: Self.time(min(max(target, limits.lowerBound), limits.upperBound)))
    }

    /// The page waits for "seeked", so the newest jump always reports. A newer jump ends an
    /// older one early; the system can too, and then this one is tried once more.
    private func jump(to time: CMTime, retrying: Bool = false) {
        seeks += 1
        seeking = true
        let current = generation, number = seeks
        // "Now" in a broadcast is not an exact time.
        let tolerance: CMTime = time.isNumeric ? .zero : .positiveInfinity
        player.seek(to: time, toleranceBefore: tolerance, toleranceAfter: tolerance) { [weak self] finished in
            Task { @MainActor in
                guard let self, current == self.generation, number == self.seeks else { return }
                if !finished, !retrying { return self.jump(to: time, retrying: true) }
                self.seeking = false
                self.emit("seeked", retrying ? ["interrupted": true] : [:])
                self.publishState()
            }
        }
    }

    private func setRate(_ value: Float) {
        rate = value
        player.defaultRate = value
        if player.timeControlStatus != .paused { player.rate = value }
        publishState()
    }

    /// The page closed this title, and may open another.
    private func stop() {
        guard isActive else { return }
        if pictureInPicture?.isPictureInPictureActive == true { pictureInPicture?.stopPictureInPicture() }
        reset()
        isActive = false
        routes.isRouteDetectionEnabled = false
        setPageTransparent(false)
        #if os(iOS)
        if UIApplication.shared.applicationState == .background { return waitForNextTitle() }
        #endif
        releaseControls()
    }

    /// Ends playback for good; the page that owned it went away.
    func end() {
        stop()
        #if os(iOS)
        if nextTitle != nil { releaseControls() }
        #endif
        setFullscreen(false)
    }

    private func releaseControls() {
        nowPlaying.clear()
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        stopWaiting()
        #endif
    }

    #if os(iOS)
    /// iOS suspends an app in the background as soon as it is silent, before the page could
    /// start the next episode. Ask for a moment, and keep the lock screen as it was.
    private func waitForNextTitle() {
        stopWaiting()
        nowPlaying.pause()
        backgroundTask = UIApplication.shared.beginBackgroundTask { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                if self.isActive { self.stopWaiting() } else { self.releaseControls() }
            }
        }
        nextTitle = Task { [weak self] in
            // Long enough for a tuner, and within the half minute iOS allows.
            try? await Task.sleep(nanoseconds: 25_000_000_000)
            if !Task.isCancelled { self?.releaseControls() }
        }
    }

    private func stopWaiting() {
        nextTitle?.cancel()
        nextTitle = nil
        if backgroundTask != .invalid { UIApplication.shared.endBackgroundTask(backgroundTask) }
        backgroundTask = .invalid
    }
    #endif

    private func reset() {
        generation += 1
        loading?.cancel()
        itemObservers = []
        if let timeObserver { player.removeTimeObserver(timeObserver) }
        timeObserver = nil
        wantsPlay = false
        ready = false
        ended = false
        seeking = false
        player.pause()
        player.replaceCurrentItem(with: nil)
    }

    private func finish() {
        ended = true
        wantsPlay = false
        emit("ended")
        publishState()
    }

    private func fail(_ error: Error?) {
        wantsPlay = false
        emit("error", ["code": Self.errorCode(error), "message": error?.localizedDescription ?? "Playback failed."])
        publishState()
    }

    private func timeControlChanged(_ status: AVPlayer.TimeControlStatus) {
        guard isActive, ready else { return }
        switch status {
        case .playing: emit("playing")
        case .waitingToPlayAtSpecifiedRate: emit("waiting")
        case .paused:
            // A call, an unplugged headphone or another app paused playback. Reaching the end does too.
            let atEnd = durationMs.map { positionMs >= $0 - 500 } ?? false
            if wantsPlay, !ended, !atEnd, player.currentItem?.status == .readyToPlay {
                wantsPlay = false
                emit("pause")
            }
        @unknown default: break
        }
        publishState()
    }

    // MARK: Lock screen

    private func perform(_ command: NowPlaying.Command) {
        switch command {
        case .play: if ended { seek(toMs: 0) }; play()
        case .pause: pause()
        case .toggle: if wantsPlay { pause() } else { perform(.play) }
        case .skip(let seconds): seek(toMs: positionMs + seconds * 1000)
        case .seek(let seconds): seek(toMs: seconds * 1000)
        case .page(let action): send("__voltNativeHost", ["type": "action", "action": action])
        }
    }

    private func publishState() {
        guard isActive, ready else { return }
        nowPlaying.update(.init(position: positionMs / 1000, duration: durationMs.map { $0 / 1000 },
                                rate: Double(rate), playing: player.timeControlStatus == .playing,
                                live: liveRangeMs != nil))
    }

    // MARK: Fullscreen and picture in picture

    private func setFullscreen(_ active: Bool) {
        guard active != isFullscreen, !active || isActive else { return }
        isFullscreen = active
        #if os(iOS)
        if UIDevice.current.userInterfaceIdiom == .phone, let scene = webView?.window?.windowScene {
            scene.requestGeometryUpdate(.iOS(interfaceOrientations: active ? .landscape : .portrait)) { _ in }
        }
        #else
        if let window = webView?.window, window.styleMask.contains(.fullScreen) != active { window.toggleFullScreen(nil) }
        #endif
        send("__voltNativeHost", ["type": "fullscreen", "active": active])
    }

    private func preparePictureInPicture() {
        guard pictureInPicture == nil, AVPictureInPictureController.isPictureInPictureSupported() else { return }
        pictureInPicture = AVPictureInPictureController(playerLayer: surface.playerLayer)
        pictureInPicture?.delegate = self
    }

    private func setPictureInPicture(_ active: Bool) {
        if active, isActive { pictureInPicture?.startPictureInPicture() } else { pictureInPicture?.stopPictureInPicture() }
    }

    fileprivate func pictureInPictureChanged(_ active: Bool) {
        send("__voltNativeHost", ["type": "pictureinpicture", "active": active])
    }

    // MARK: AirPlay

    private func airPlayChanged() {
        guard isActive else { return }
        send("__voltNativeHost", ["type": "airplay", "available": routes.multipleRoutesDetected,
                                  "active": player.isExternalPlaybackActive])
    }

    // MARK: System

    private func observeSystem() {
        let center = NotificationCenter.default
        #if os(iOS)
        center.publisher(for: AVAudioSession.interruptionNotification).receive(on: DispatchQueue.main).sink { [weak self] note in
            MainActor.assumeIsolated {
                // The pause itself arrives through timeControlStatus.
                guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                      AVAudioSession.InterruptionType(rawValue: raw) == .ended,
                      let options = note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt,
                      AVAudioSession.InterruptionOptions(rawValue: options).contains(.shouldResume) else { return }
                self?.play()
            }
        }.store(in: &observers)
        #else
        for (name, active) in [(NSWindow.didEnterFullScreenNotification, true), (NSWindow.didExitFullScreenNotification, false)] {
            center.publisher(for: name).receive(on: DispatchQueue.main).sink { [weak self] note in
                MainActor.assumeIsolated {
                    guard let self, let window = note.object as? NSWindow, window === self.webView?.window else { return }
                    self.setFullscreen(active)
                }
            }.store(in: &observers)
        }
        #endif
    }

    private func activateAudio() {
        #if os(iOS)
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .moviePlayback)
        try? session.setActive(true)
        #endif
    }

    private func setPageTransparent(_ transparent: Bool) {
        #if os(iOS)
        webView?.isOpaque = !transparent
        webView?.backgroundColor = transparent ? .clear : .systemBackground
        webView?.scrollView.backgroundColor = transparent ? .clear : .systemBackground
        #else
        webView?.setValue(!transparent, forKey: "drawsBackground")
        #endif
    }

    // MARK: State

    private var positionMs: Double {
        let seconds = player.currentTime().seconds
        return seconds.isFinite ? max(0, seconds * 1000) : 0
    }

    private var durationMs: Double? {
        guard let seconds = player.currentItem?.duration.seconds, seconds.isFinite, seconds > 0 else { return nil }
        return seconds * 1000
    }

    /// The part of a broadcast that can be watched; nil for a film.
    private var liveRangeMs: ClosedRange<Double>? {
        guard isBroadcast, let item = player.currentItem, item.duration.isIndefinite, item.status == .readyToPlay,
              let range = item.seekableTimeRanges.last?.timeRangeValue else { return nil }
        let start = range.start.seconds * 1000, end = range.end.seconds * 1000
        return start.isFinite && end.isFinite && start <= end ? start...end : nil
    }

    private var bufferedMs: Double {
        let position = player.currentTime()
        let ranges = player.currentItem?.loadedTimeRanges.map(\.timeRangeValue) ?? []
        let end = ranges.first { $0.containsTime(position) }?.end.seconds ?? position.seconds
        return end.isFinite ? max(0, end * 1000) : 0
    }

    private func emit(_ type: String, _ extra: [String: Any] = [:]) {
        let size = player.currentItem?.presentationSize ?? .zero
        let live: [String: Any] = liveRangeMs.map {
            ["live": true, "seekStartMs": $0.lowerBound, "seekEndMs": $0.upperBound]
        } ?? [:]
        send("__voltNativeVideo", [
            "type": type, "positionMs": positionMs, "durationMs": durationMs ?? -1, "bufferedMs": bufferedMs,
            "paused": !wantsPlay, "ended": ended, "ready": ready,
            "videoWidth": Int(size.width), "videoHeight": Int(size.height),
        ].merging(live) { _, new in new }.merging(extra) { _, new in new })
    }

    private func send(_ function: String, _ message: [String: Any]) {
        webView?.evaluateJavaScript("window.\(function)&&window.\(function)(\(Self.json(message)))", completionHandler: nil)
    }

    private static func time(_ milliseconds: Double) -> CMTime {
        CMTime(value: CMTimeValue(milliseconds.rounded()), timescale: 1000)
    }

    private static func json(_ value: [String: Any]) -> String {
        (try? JSONSerialization.data(withJSONObject: value)).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
    }

    private static func quoted(_ text: String) -> String {
        (try? JSONEncoder().encode(text)).map { String(decoding: $0, as: UTF8.self) } ?? "\"\""
    }

    static func cookie(_ cookie: HTTPCookie, matches url: URL) -> Bool {
        guard let host = url.host?.lowercased(), !cookie.isSecure || url.scheme == "https" else { return false }
        let domain = cookie.domain.lowercased()
        let hostMatches = domain.hasPrefix(".") ? host == domain.dropFirst() || host.hasSuffix(domain) : host == domain
        return hostMatches && url.path.hasPrefix(cookie.path)
    }

    /// The matching MediaError code: 2 for the network, 3 for decoding, 4 for anything else.
    static func errorCode(_ error: Error?) -> Int {
        // CoreMedia reports HTTP failures while streaming with codes of its own.
        let coreMediaNetwork: Set<Int> = [-12660, -12661, -12884, -12889, -12937, -12938, -16845]
        var next = error as NSError?
        while let current = next {
            if current.domain == NSURLErrorDomain { return 2 }
            if current.domain == "CoreMediaErrorDomain", coreMediaNetwork.contains(current.code) { return 2 }
            if current.domain == AVFoundationErrorDomain {
                switch AVError.Code(rawValue: current.code) {
                case .decodeFailed, .decoderNotFound, .decoderTemporarilyUnavailable: return 3
                default: break
                }
            }
            next = current.userInfo[NSUnderlyingErrorKey] as? NSError
        }
        return 4
    }
}

extension NativeVideo: AVPictureInPictureControllerDelegate {
    nonisolated func pictureInPictureControllerDidStartPictureInPicture(_ controller: AVPictureInPictureController) {
        Task { @MainActor in self.pictureInPictureChanged(true) }
    }

    nonisolated func pictureInPictureControllerDidStopPictureInPicture(_ controller: AVPictureInPictureController) {
        Task { @MainActor in self.pictureInPictureChanged(false) }
    }

    nonisolated func pictureInPictureController(_ controller: AVPictureInPictureController,
                                                failedToStartPictureInPictureWithError error: Error) {
        Task { @MainActor in self.pictureInPictureChanged(false) }
    }

    nonisolated func pictureInPictureController(_ controller: AVPictureInPictureController,
                                                restoreUserInterfaceForPictureInPictureStopWithCompletionHandler completionHandler: @escaping (Bool) -> Void) {
        completionHandler(true)
    }
}
