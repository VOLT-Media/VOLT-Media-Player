import SwiftUI

/// A page opened on top of a tab.
enum Page: Hashable {
    case title(library: String, slug: String)
    case person(id: String)
    case collection(id: String)
    case playlist(id: String)
}

/// Something to put on the screen. A title without a video of its own, such as a show, is looked up first.
enum PlaySource: Hashable {
    case video(PlayTarget)
    case title(library: String, slug: String)

    init(_ card: TitleCard, library: String) {
        self = PlayTarget(card).map(PlaySource.video) ?? .title(library: library, slug: card.titleSlug)
    }
}

/// What is playing over the tabs, if anything.
@MainActor
@Observable
final class Theater {
    enum Show: Hashable, Identifiable {
        /// Later entries follow by themselves, as in a playlist.
        case videos([PlaySource])
        case channel(LiveGuide.Channel, among: [LiveGuide.Channel])
        var id: Self { self }
    }
    var show: Show?

    func play(_ source: PlaySource) { show = .videos([source]) }
}

struct MainScreen: View {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var scenePhase
    @State private var theater = Theater()
    @State private var libraries: [Library] = []
    @State private var hasLiveTv = false
    @State private var tab = "home"

    var body: some View {
        TabView(selection: $tab) {
            TabPage("Home", "home") { HomeScreen() }
            ForEach(libraries) { library in
                TabPage(library.name, "library-\(library.slug)") { LibraryScreen(library: library) }
            }
            if hasLiveTv { TabPage("Live TV", "live") { LiveTvScreen() } }
            TabPage("My lists", "lists") { ListsScreen() }
            TabPage("Search", "search") { SearchScreen() }
            TabPage("Settings", "settings") { SettingsScreen() }
        }
        .environment(theater)
        .fullScreenCover(item: $theater.show, onDismiss: model.changed) { show in
            PlayerScreen(show: show).environment(model).environment(theater)
        }
        .task(id: model.revision) { await loadTabs() }
        .onChange(of: scenePhase) { _, phase in
            // Others may have watched something while the Apple TV slept.
            if phase == .active, theater.show == nil { model.changed() }
        }
    }

    private func loadTabs() async {
        guard let client = model.client else { return }
        do {
            // Music has no player here yet, and a row of songs that won't play helps nobody.
            let found = try await client.libraries().filter { $0.isMusic != true }
            if found != libraries { libraries = found }
            let live = (try? await client.liveTv(guide: false))?.enabled == true
            if live != hasLiveTv { hasLiveTv = live }
        } catch { model.report(error) }
    }
}

/// One tab, with its own trail of opened pages.
private struct TabPage<Content: View>: View {
    let name: String
    let tag: String
    let content: Content

    init(_ name: String, _ tag: String, @ViewBuilder content: () -> Content) {
        self.name = name
        self.tag = tag
        self.content = content()
    }

    var body: some View {
        NavigationStack { content }
        .tabItem { Text(name) }
        .tag(tag)
    }
}

/// Loads something, says so when that fails, and loads it again whenever something was watched.
/// A failed renewal keeps what is already on the screen.
struct Loader<Value, Content: View>: View {
    let missing: String
    let load: (VoltClient) async throws -> Value?
    let content: (Value) -> Content
    @Environment(AppModel.self) private var model
    @State private var value: Value?
    @State private var problem: String?
    @State private var attempt = 0

    init(missing: String = "This isn’t on the server any more.", load: @escaping (VoltClient) async throws -> Value?,
         @ViewBuilder content: @escaping (Value) -> Content) {
        self.missing = missing
        self.load = load
        self.content = content
    }

    var body: some View {
        Group {
            if let value { content(value) }
            else if let problem { Notice(title: "That didn’t load", message: problem) { attempt += 1 } }
            // Something has to hold the focus while loading, or Back has nothing to go back from.
            else { ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity).focusable() }
        }
        .task(id: [attempt, model.revision]) {
            guard let client = model.client else { return }
            do {
                if let loaded = try await load(client) { value = loaded; problem = nil }
                else { value = nil; problem = missing }
            } catch { problem = model.report(error) ?? problem }
        }
    }
}
