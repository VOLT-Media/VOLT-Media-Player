import SwiftUI

struct HomeScreen: View {
    var body: some View {
        Loader { try await $0.home() } content: { home in
            if home.isEmpty {
                Notice(title: "Nothing here yet", message: "Add movies or shows in VOLT on your server, and they appear here.").focusable()
            } else { HomeRows(home: home) }
        }
    }
}

private struct HomeRows: View {
    let home: Home
    @Environment(AppModel.self) private var model
    @Environment(Theater.self) private var theater
    @State private var spotlight: Spotlight?
    @State private var path: Page?

    /// The card the remote is on, shown large above the rows.
    private struct Spotlight: Hashable {
        let title: String
        let detail: String?
        let summary: String?
        let backdrop: String?
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 50) {
                header
                if !home.continueWatching.isEmpty { entries("Continue watching", home.continueWatching, resume: true) }
                if !home.nextUp.isEmpty { entries("Next up", home.nextUp, resume: false) }
                ForEach(home.recentRails.filter { !$0.items.isEmpty && $0.library.isMusic != true }) { rail in
                    Shelf(title: "New in \(rail.library.name)") {
                        ForEach(rail.items) { item in
                            TitleCardView(item: item, library: rail.library.slug, open: { path = $0 }) { focused in
                                if focused { spotlight = Spotlight(title: item.title, detail: item.subtitle, summary: item.summary, backdrop: item.backdropUrl) }
                            }
                        }
                    }
                }
            }
            .padding(.bottom, 60)
        }
        .scrollClipDisabled()
        .background { backdrop }
        .navigationDestination(item: $path) { PageView(page: $0) }
        .task {
            // People also watch on their phones, and new films arrive.
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(60))
                if !Task.isCancelled, theater.show == nil { model.changed() }
            }
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(spotlight?.title ?? "Welcome, \(model.account?.displayName ?? "you")").font(Theme.title(44, relativeTo: .title2)).lineLimit(1)
            Text(spotlight?.detail ?? " ").font(.callout).foregroundStyle(Theme.muted).lineLimit(1)
            Text(spotlight?.summary ?? " ").font(.callout).lineLimit(2, reservesSpace: true).frame(maxWidth: 1100, alignment: .leading)
            Text("Press to play. Hold for details.").font(.caption2).foregroundStyle(Theme.muted)
        }
        .frame(height: 230, alignment: .bottomLeading)
        .accessibilityHidden(true)
    }

    private var backdrop: some View {
        ZStack {
            Theme.background
            if let path = spotlight?.backdrop {
                Artwork(path: path, name: "", width: 960).opacity(0.4).id(path).transition(.opacity)
                LinearGradient(colors: [Theme.background.opacity(0.3), Theme.background], startPoint: .top, endPoint: .bottom)
            }
        }
        .ignoresSafeArea()
        .animation(.easeInOut(duration: 0.4), value: spotlight?.backdrop)
    }

    private func entries(_ title: String, _ entries: [WatchEntry], resume: Bool) -> some View {
        Shelf(title: title) {
            ForEach(entries) { entry in
                let left = entry.positionMs.flatMap { position in durationText(entry.runtimeMs.map { $0 - position }) }.map { "\($0) left" }
                Card(shape: .wide, title: entry.title, subtitle: entry.subtitle ?? (entry.playableTitle == entry.title ? left : entry.playableTitle),
                     artwork: entry.backdropUrl ?? entry.posterUrl, progress: resume ? entry.progress : nil,
                     hold: { path = .title(library: entry.librarySlug, slug: entry.titleSlug) },
                     focusChanged: { focused in
                         if focused { spotlight = Spotlight(title: entry.title, detail: [entry.subtitle, left].compactMap { $0 }.joined(separator: " · "),
                                                            summary: nil, backdrop: entry.backdropUrl) }
                     },
                     select: { theater.play(.video(PlayTarget(playableRef: entry.playableRef, resume: resume))) })
            }
        }
    }
}

/// A poster of a movie or show, the same everywhere it appears.
struct TitleCardView: View {
    let item: TitleCard
    let library: String
    let open: (Page) -> Void
    var focusChanged: ((Bool) -> Void)?
    @Environment(Theater.self) private var theater

    var body: some View {
        Card(shape: .poster, title: item.title, subtitle: item.subtitle, artwork: item.posterUrl, progress: item.progress,
             watched: item.userData?.played == true, hold: { open(.title(library: library, slug: item.titleSlug)) },
             focusChanged: focusChanged, select: { theater.play(PlaySource(item, library: library)) })
    }
}
