import AVKit
import SwiftUI

struct PlayerScreen: View {
    let show: Theater.Show
    @Environment(AppModel.self) private var app
    @State private var model: PlayerModel?

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let model { PlayerStage(model: model) }
        }
        .task {
            guard model == nil, let client = app.client else { return }
            let made = PlayerModel(show, app: app, client: client)
            model = made
            made.begin()
        }
        .onDisappear { model?.close() }
    }
}

private struct PlayerStage: View {
    let model: PlayerModel
    @Environment(\.dismiss) private var dismiss
    @FocusState private var waiting: Bool

    var body: some View {
        switch model.stage {
        case .playing: VideoController(model: model, controls: Controls(model)).ignoresSafeArea()
        case .loading(let title):
            VStack(spacing: 30) {
                ProgressView()
                Text(title ?? "Opening…").font(.headline).multilineTextAlignment(.center)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .focusable().focused($waiting)
            .onAppear { waiting = true }
            .accessibilityElement(children: .combine)
            .onExitCommand { dismiss() }
        case .upNext(let episode): UpNext(episode: episode, play: model.playNext) { dismiss() }
        case .failed(let message):
            VStack(spacing: 30) {
                Text("Playback stopped").font(.title2.bold())
                Text(message).foregroundStyle(Theme.muted).multilineTextAlignment(.center).frame(maxWidth: 1000).accessibilityIdentifier("problem")
                HStack(spacing: 24) {
                    Button("Try again", action: model.tryAgain).buttonStyle(ActionStyle(prominent: true))
                    Button("Go back") { dismiss() }.buttonStyle(ActionStyle())
                }
            }
            .onExitCommand { dismiss() }
        case .finished: Color.clear.onAppear { dismiss() }
        }
    }
}

private struct UpNext: View {
    let episode: Playable
    let play: () -> Void
    let stop: () -> Void
    @State private var seconds = 10
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 70) {
            Artwork(path: episode.backdropUrl ?? episode.posterUrl, name: episode.title, width: 700)
                .frame(width: 700, height: 394).clipShape(RoundedRectangle(cornerRadius: Theme.cardRadius))
            VStack(alignment: .leading, spacing: 26) {
                Text("Up next in \(seconds)").font(.callout).foregroundStyle(Theme.accent).monospacedDigit()
                Text(episode.title).font(Theme.title(44, relativeTo: .title2)).lineLimit(2)
                Text(episode.subtitle ?? "").foregroundStyle(Theme.muted)
                HStack(spacing: 24) {
                    Button("Play now", action: play).buttonStyle(ActionStyle(prominent: true)).focused($focused).accessibilityIdentifier("playNext")
                    Button("Stop here", action: stop).buttonStyle(ActionStyle())
                }
            }
            .frame(maxWidth: 760, alignment: .leading)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear { focused = true }
        .onExitCommand(perform: stop)
        .task {
            while seconds > 0 {
                try? await Task.sleep(for: .seconds(1))
                if Task.isCancelled { return }
                seconds -= 1
            }
            play()
        }
    }
}

/// What the system's controls show. SwiftUI only notices changes that a view's body reads, so it is gathered there.
@MainActor
private struct Controls: Equatable {
    let segment: MediaSegment?
    let hasNext: Bool
    let subtitleTracks: [SubtitleTrack]
    let subtitle: Int?
    let audioTracks: [AudioTrack]
    let audio: Int?
    let quality: Quality

    init(_ model: PlayerModel) {
        segment = model.segment
        hasNext = model.hasNext
        subtitleTracks = model.subtitleTracks
        subtitle = model.subtitle
        audioTracks = model.audioTracks
        audio = model.audio
        quality = model.chosenQuality
    }
}

/// The system's player, with VOLT's subtitles over the video and its choices in the controls.
private struct VideoController: UIViewControllerRepresentable {
    let model: PlayerModel
    let controls: Controls

    func makeCoordinator() -> Coordinator { Coordinator(model) }

    func makeUIViewController(context: Context) -> Host {
        let controller = AVPlayerViewController()
        controller.player = model.player
        controller.delegate = context.coordinator
        controller.appliesPreferredDisplayCriteriaAutomatically = true
        // VOLT draws subtitles itself, so the system's list of them would do nothing.
        controller.allowedSubtitleOptionLanguages = []
        return Host(controller: controller, model: model)
    }

    func updateUIViewController(_ host: Host, context: Context) {
        // Setting these again closes a menu someone has open, so only do it for a real change.
        guard host.shown != controls else { return }
        host.shown = controls
        host.controller.contextualActions = actions
        host.controller.transportBarCustomMenuItems = menus
    }

    private var actions: [UIAction] {
        var actions: [UIAction] = []
        if let segment = controls.segment {
            actions.append(UIAction(title: segment.skipLabel, image: UIImage(systemName: "forward.end")) { [model] _ in model.skip(segment) })
            if segment.type == "Outro", controls.hasNext {
                actions.insert(UIAction(title: "Play next", image: UIImage(systemName: "play.fill")) { [model] _ in model.playNext() }, at: 0)
            }
        }
        return actions
    }

    private var menus: [UIMenuElement] {
        guard !model.isLive else { return [] }
        var menus: [UIMenuElement] = []
        if !controls.subtitleTracks.isEmpty {
            var items = [UIAction(title: "Off", state: controls.subtitle == nil ? .on : .off) { [model] _ in model.chooseSubtitles(nil) }]
            for (index, track) in controls.subtitleTracks.enumerated() where ["READY", "PENDING"].contains(track.status) || track.requiresTranscode {
                items.append(UIAction(title: track.label(index), state: controls.subtitle == track.streamIndex ? .on : .off) { [model] _ in model.chooseSubtitles(track) })
            }
            menus.append(UIMenu(title: "Subtitles", image: UIImage(systemName: "captions.bubble"), options: .singleSelection, children: items))
        }
        if controls.audioTracks.count > 1 {
            menus.append(UIMenu(title: "Audio language", image: UIImage(systemName: "globe"), options: .singleSelection, children: controls.audioTracks.enumerated().map { index, track in
                UIAction(title: track.label(index), state: controls.audio == track.streamIndex ? .on : .off) { [model] _ in model.chooseAudio(track) }
            }))
        }
        menus.append(UIMenu(title: "Picture quality", image: UIImage(systemName: "slider.horizontal.3"), options: .singleSelection, children: Quality.choices.map { choice in
            UIAction(title: choice.name, state: controls.quality == choice ? .on : .off) { [model] _ in model.chooseQuality(choice) }
        }))
        if controls.hasNext { menus.append(UIAction(title: "Play next", image: UIImage(systemName: "forward.end.fill")) { [model] _ in model.playNext() }) }
        return menus
    }

    @MainActor
    final class Coordinator: NSObject, @preconcurrency AVPlayerViewControllerDelegate {
        private let model: PlayerModel
        private nonisolated let isLive: Bool

        init(_ model: PlayerModel) {
            self.model = model
            isLive = model.isLive
        }

        func playerViewController(_ controller: AVPlayerViewController, willTransitionToVisibilityOfTransportBar visible: Bool,
                                  with coordinator: AVPlayerViewControllerAnimationCoordinator) {
            model.showsControls = visible
        }

        func nextChannelInterstitialViewController(for controller: AVPlayerViewController) -> UIViewController { interstitial(1) }
        func previousChannelInterstitialViewController(for controller: AVPlayerViewController) -> UIViewController { interstitial(-1) }

        func playerViewController(_ controller: AVPlayerViewController, skipToNextChannel completion: @escaping (Bool) -> Void) {
            model.changeChannel(by: 1)
            completion(model.neighbor(1) != nil)
        }
        func playerViewController(_ controller: AVPlayerViewController, skipToPreviousChannel completion: @escaping (Bool) -> Void) {
            model.changeChannel(by: -1)
            completion(model.neighbor(-1) != nil)
        }

        private func interstitial(_ step: Int) -> UIViewController {
            let channel = model.neighbor(step)
            return UIHostingController(rootView: Text(channel.map { "\($0.number)  \($0.name)" } ?? "").font(.title.bold()))
        }
        // Films have no neighbouring channel, so the gesture must not be offered for them.
        nonisolated override func responds(to selector: Selector!) -> Bool {
            let isChannelStep = selector.map { NSStringFromSelector($0).contains("Channel") } ?? false
            return isChannelStep && !isLive ? false : super.responds(to: selector)
        }
    }

    /// Holds the system player, so that a remote's channel buttons can be heard as well.
    final class Host: UIViewController {
        let controller: AVPlayerViewController
        var shown: Controls?
        private let model: PlayerModel

        init(controller: AVPlayerViewController, model: PlayerModel) {
            self.controller = controller
            self.model = model
            super.init(nibName: nil, bundle: nil)
        }
        required init?(coder: NSCoder) { fatalError("Not used") }

        override var preferredFocusEnvironments: [UIFocusEnvironment] { [controller] }

        override func viewDidLoad() {
            super.viewDidLoad()
            addChild(controller)
            controller.view.frame = view.bounds
            controller.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            view.addSubview(controller.view)
            controller.didMove(toParent: self)

            let overlay = UIHostingController(rootView: SubtitleOverlay(model: model))
            overlay.view.backgroundColor = .clear
            overlay.view.isUserInteractionEnabled = false
            guard let space = controller.contentOverlayView else { return }
            controller.addChild(overlay)
            overlay.view.frame = space.bounds
            overlay.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            space.addSubview(overlay.view)
            overlay.didMove(toParent: controller)
        }

        override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
            if model.isLive, let type = presses.first?.type, type == .pageUp || type == .pageDown {
                model.changeChannel(by: type == .pageUp ? 1 : -1)
            } else { super.pressesBegan(presses, with: event) }
        }
    }
}

private struct SubtitleOverlay: View {
    let model: PlayerModel

    var body: some View {
        let style = model.look
        ZStack {
            lines(model.cues.filter { $0.atTop || style.position == .top }, style).frame(maxHeight: .infinity, alignment: .top)
            lines(model.cues.filter { !$0.atTop && style.position != .top }, style)
                .padding(.bottom, model.showsControls ? 270 : style.position == .raised ? 150 : 0).frame(maxHeight: .infinity, alignment: .bottom)
            if let note = model.note {
                Text(note).font(.callout).padding(.horizontal, 30).padding(.vertical, 16).background(.black.opacity(0.7), in: Capsule())
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
            }
        }
        .padding(.horizontal, 90).padding(.vertical, 60)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .ignoresSafeArea()
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("subtitles")
    }

    private func lines(_ cues: [SubtitleCue], _ style: PlayerPreferences) -> some View {
        VStack(spacing: 6) {
            ForEach(Array(cues.flatMap(\.lines).enumerated()), id: \.offset) { _, line in styled(line, style) }
        }
    }

    @ViewBuilder
    private func styled(_ runs: [SubtitleCue.Run], _ style: PlayerPreferences) -> some View {
        let text = Text(runs.reduce(into: AttributedString()) { whole, run in
            var part = AttributedString(run.text)
            var font = Font.system(size: 52 * style.size.scale, weight: run.bold ? .heavy : .semibold)
            if run.italic { font = font.italic() }
            part.font = font
            if run.underline { part.underlineStyle = Text.LineStyle.single }
            whole += part
        })
        .foregroundStyle(style.color == .yellow ? Color(red: 1, green: 0.9, blue: 0.3) : style.color == .cyan ? Theme.accent : .white)
        .multilineTextAlignment(.center)
        switch style.background {
        case .outline:
            text.shadow(color: .black, radius: 1, x: 2, y: 2).shadow(color: .black, radius: 1, x: -2, y: -2).shadow(color: .black, radius: 4)
        case .shade: text.padding(.horizontal, 16).background(.black.opacity(0.55))
        case .solid: text.padding(.horizontal, 16).background(.black)
        }
    }
}
