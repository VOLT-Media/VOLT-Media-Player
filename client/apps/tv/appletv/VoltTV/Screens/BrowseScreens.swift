import SwiftUI

private let gridColumns = Array(repeating: GridItem(.fixed(228), spacing: 72, alignment: .top), count: 6)

/// Every title in one library. More are fetched as the remote gets near the end.
struct LibraryScreen: View {
    let library: Library
    @Environment(AppModel.self) private var model
    @State private var items: [TitleCard] = []
    @State private var total: Int?
    @State private var problem: String?
    @State private var loading = false
    @State private var lastFocused = 0
    @State private var page: Page?

    var body: some View {
        Group {
            if !items.isEmpty { grid }
            else if let problem { Notice(title: "That didn’t load", message: problem) { Task { await loadMore() } } }
            else if total == 0 { Notice(title: "\(library.name) is empty", message: "Titles appear here once your server has found them.").focusable() }
            else { ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity).focusable() }
        }
        .navigationDestination(item: $page) { PageView(page: $0) }
        .task(id: model.revision) {
            if items.isEmpty { await loadMore() } else { await renew() }
        }
    }

    private var grid: some View {
        ScrollView {
            LazyVGrid(columns: gridColumns, spacing: 48) {
                ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                    TitleCardView(item: item, library: library.slug, open: { page = $0 }) { if $0 { lastFocused = index } }
                        .onAppear { if index >= items.count - 18 { Task { await loadMore() } } }
                }
            }
            .padding(.vertical, 40)
            if let problem { Button("\(problem) Try again") { Task { await loadMore() } }.buttonStyle(ActionStyle()) }
        }
        .scrollClipDisabled()
    }

    private func loadMore() async {
        guard !loading, let client = model.client, total.map({ items.count < $0 }) ?? true else { return }
        loading = true
        defer { loading = false }
        problem = nil
        do {
            let next = try await client.library(library.slug, offset: items.count)
            let known = Set(items.map(\.id))
            let fresh = next.items.filter { !known.contains($0.id) }
            items += fresh
            // A library that changed meanwhile can repeat titles. Stop there rather than ask forever.
            total = fresh.isEmpty ? items.count : next.totalCount
        } catch { problem = model.report(error) }
    }

    /// Only the part people are looking at can have changed by watching something.
    private func renew() async {
        let start = lastFocused / VoltClient.pageSize * VoltClient.pageSize
        guard let client = model.client, let fresh = try? await client.library(library.slug, offset: start) else { return }
        let renewed = Dictionary(fresh.items.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        if fresh.totalCount != total, start == 0 { items = fresh.items; total = fresh.totalCount }
        else { items = items.map { renewed[$0.id] ?? $0 } }
    }
}

struct SearchScreen: View {
    @Environment(AppModel.self) private var model
    @State private var text = ""
    @State private var results: SearchResults?
    @State private var people: [PersonMatch] = []
    @State private var problem: String?
    @State private var page: Page?

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 50) {
                if let problem { Notice(title: "Search didn’t work", message: problem) }
                else if let results {
                    if results.totalCount == 0 && people.isEmpty { Notice(title: "No matches", message: "Nothing on your server matches “\(text)”. Check the spelling, or try fewer letters.") }
                    ForEach(results.libraries.filter { !$0.items.isEmpty && $0.library.isMusic != true }) { group in
                        Shelf(title: group.library.name) {
                            ForEach(group.items) { TitleCardView(item: $0, library: group.library.slug, open: { page = $0 }) }
                        }
                    }
                    if !people.isEmpty {
                        Shelf(title: "People") {
                            ForEach(people) { person in
                                Card(shape: .person, title: person.name, subtitle: person.titleCount == 1 ? "1 title" : "\(person.titleCount) titles",
                                     artwork: person.photoUrl) { page = .person(id: person.id) }
                            }
                        }
                    }
                }
            }
            .padding(.vertical, 40)
        }
        .scrollClipDisabled()
        .searchable(text: $text, prompt: "Movies, shows and people")
        .navigationDestination(item: $page) { PageView(page: $0) }
        .task(id: "\(model.revision) \(text)") {
            let wanted = text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !wanted.isEmpty else { results = nil; people = []; problem = nil; return }
            // Wait for a pause in the typing.
            try? await Task.sleep(for: .milliseconds(300))
            guard !Task.isCancelled, let client = model.client else { return }
            // Titles are what most people want, so trouble finding people must not hide them.
            async let named = client.searchPeople(wanted)
            do {
                results = try await client.search(wanted)
                people = (try? await named) ?? []
                problem = nil
            } catch { problem = model.report(error) ?? problem }
        }
    }
}

/// What this person keeps: their list, and the collections and playlists they can see.
struct ListsScreen: View {
    private struct Lists { let favorites: SearchResults; let saved: SavedLists }
    @State private var page: Page?

    var body: some View {
        Loader { client in
            async let favorites = client.search("", favoritesOnly: true)
            async let saved = client.savedLists()
            return try await Lists(favorites: favorites, saved: saved)
        } content: { lists in
            let favorites = lists.favorites.libraries.filter { $0.library.isMusic != true }
            if favorites.allSatisfy(\.items.isEmpty) && lists.saved.collections.isEmpty && lists.saved.playlists.isEmpty {
                Notice(title: "Your lists are empty", message: "Hold a movie or show to open its details, then choose Add to My List. Collections and playlists made in VOLT appear here too.").focusable()
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 50) {
                        if favorites.contains(where: { !$0.items.isEmpty }) {
                            Shelf(title: "My List") {
                                ForEach(favorites) { group in
                                    ForEach(group.items) { TitleCardView(item: $0, library: group.library.slug, open: { page = $0 }) }
                                }
                            }
                        }
                        shelf("Collections", lists.saved.collections) { .collection(id: $0) }
                        shelf("Playlists", lists.saved.playlists) { .playlist(id: $0) }
                    }
                    .padding(.vertical, 40)
                }
                .scrollClipDisabled()
            }
        }
        .navigationDestination(item: $page) { PageView(page: $0) }
    }

    @ViewBuilder
    private func shelf(_ title: String, _ lists: [SavedList], page target: @escaping (String) -> Page) -> some View {
        if !lists.isEmpty {
            Shelf(title: title) {
                ForEach(lists) { list in
                    Card(shape: .poster, title: list.name, subtitle: list.itemIds.count == 1 ? "1 title" : "\(list.itemIds.count) titles",
                         artwork: list.titles.first { $0.posterUrl != nil }?.posterUrl) { page = target(list.id) }
                }
            }
        }
    }
}

/// One collection or playlist. A playlist plays on in its own order.
struct ListScreen: View {
    let id: String
    let isPlaylist: Bool
    @Environment(Theater.self) private var theater
    @State private var page: Page?

    var body: some View {
        Loader { try await (isPlaylist ? $0.playlist(id) : $0.collection(id)) } content: { list in
            ScrollView {
                VStack(alignment: .leading, spacing: 40) {
                    Text(list.name).font(Theme.title(44, relativeTo: .title2))
                    if list.rows.isEmpty { Notice(title: "Nothing in here yet", message: "Add titles to it in VOLT on a phone or computer.").focusable() }
                    if isPlaylist, !list.rows.isEmpty {
                        Button("Play all") { play(list, from: 0) }.buttonStyle(ActionStyle(prominent: true))
                    }
                    LazyVGrid(columns: gridColumns, spacing: 48) {
                        ForEach(Array(list.rows.enumerated()), id: \.element.id) { index, row in
                            Card(shape: .poster, title: row.title.title, subtitle: row.title.episodeTitle ?? row.title.subtitle, artwork: row.title.posterUrl,
                                 hold: { page = .title(library: row.title.librarySlug, slug: row.title.titleSlug) }) { play(list, from: index) }
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 40)
            }
            .scrollClipDisabled()
        }
        .navigationDestination(item: $page) { PageView(page: $0) }
    }

    private func play(_ list: SavedListDetail, from index: Int) {
        let sources = list.rows[index...].map { row -> PlaySource in
            // A title of its own is looked up, as that also knows where it was left.
            if row.title.episodeTitle != nil, let ref = row.title.playableRef { return .video(PlayTarget(playableRef: ref, resume: true)) }
            return .title(library: row.title.librarySlug, slug: row.title.titleSlug)
        }
        theater.show = .videos(isPlaylist ? sources : [sources[0]])
    }
}
