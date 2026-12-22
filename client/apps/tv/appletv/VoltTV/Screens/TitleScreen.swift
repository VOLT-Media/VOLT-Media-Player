import SwiftUI

struct PageView: View {
    let page: Page

    var body: some View {
        switch page {
        case .title(let library, let slug): TitleScreen(library: library, slug: slug)
        case .person(let id): PersonScreen(id: id)
        case .collection(let id): ListScreen(id: id, isPlaylist: false)
        case .playlist(let id): ListScreen(id: id, isPlaylist: true)
        }
    }
}

struct TitleScreen: View {
    let library: String
    let slug: String

    var body: some View {
        Loader { try await $0.title(library: library, title: slug) } content: { TitleDetails(title: $0, library: library) }
    }
}

private struct TitleDetails: View {
    let title: TitleDetail
    let library: String
    @Environment(AppModel.self) private var model
    @Environment(Theater.self) private var theater
    @State private var credits: [Credit] = []
    @State private var problem: String?
    @State private var page: Page?
    /// What was just pressed, until the server's answer arrives with the renewed title.
    @State private var favorite: Bool?
    @State private var played: Bool?
    @FocusState private var playFocused: Bool

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 50) {
                header
                if title.isSeries { Episodes(title: title, library: library) }
                people("Cast", credits.filter { $0.character != nil || $0.kind.uppercased() == "ACTOR" || $0.kind.uppercased() == "CAST" })
            }
            .padding(.bottom, 60)
        }
        .scrollClipDisabled()
        .background { backdrop }
        .defaultFocus($playFocused, true)
        .onAppear { playFocused = true }
        .navigationDestination(item: $page) { PageView(page: $0) }
        .task { credits = (try? await model.client?.credits(title.titleId)) ?? [] }
        .onChange(of: title) { favorite = nil; played = nil }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 24) {
            Text(title.title).font(Theme.title(64, relativeTo: .largeTitle)).lineLimit(2).minimumScaleFactor(0.6)
            Text(facts).font(.callout).foregroundStyle(Theme.muted)
            if let summary = title.summary, !summary.isEmpty { Text(summary).font(.callout).lineLimit(5) }
            HStack(spacing: 24) {
                Button(playLabel) { theater.play(PlayTarget(title).map(PlaySource.video) ?? .title(library: library, slug: title.titleSlug)) }
                    .buttonStyle(ActionStyle(prominent: true)).focused($playFocused).accessibilityIdentifier("play")
                if let target = PlayTarget(title), target.resume {
                    Button("Start over") { theater.play(.video(PlayTarget(playableRef: target.playableRef, resume: false))) }.buttonStyle(ActionStyle())
                }
                Button(isFavorite ? "Remove from My List" : "Add to My List") { mark { favorite = !isFavorite; _ = try await $0.setFavorite(title.titleRef, favorite!) } }
                    .buttonStyle(ActionStyle())
                Button(isPlayed ? "Mark as unwatched" : "Mark as watched") { mark { played = !isPlayed; _ = try await $0.setPlayed(title.titleRef, played!) } }
                    .buttonStyle(ActionStyle())
            }
            .padding(.top, 12)
            Problem(text: problem)
        }
        .frame(maxWidth: 1250, minHeight: 520, alignment: .bottomLeading)
        .frame(maxWidth: .infinity, alignment: .leading)
        .focusSection()
    }

    private var backdrop: some View {
        ZStack {
            Theme.background
            if let path = title.backdropUrl {
                Artwork(path: path, name: "", width: 1280).opacity(0.55)
                LinearGradient(colors: [Theme.background, Theme.background.opacity(0.2)], startPoint: .leading, endPoint: .trailing)
                LinearGradient(colors: [.clear, Theme.background], startPoint: .center, endPoint: .bottom)
            }
        }
        .ignoresSafeArea()
    }

    private var facts: String {
        let seasons = title.orderedSeasons.filter { $0.seasonNumber > 0 }.count
        let facts: [String?] = [
            title.metadata?.year.map(String.init) ?? (title.isSeries ? nil : title.subtitle), title.metadata?.officialRating,
            title.isSeries ? seasons == 0 ? nil : seasons == 1 ? "1 season" : "\(seasons) seasons" : durationText(title.runtimeMs),
            title.metadata?.combinedRating.map { "★ " + $0.formatted(.number.precision(.fractionLength(1))) },
            title.metadata?.genres?.prefix(3).joined(separator: ", "), title.mediaFeatures?.joined(separator: " · "),
        ]
        return facts.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: "  ·  ")
    }

    private var playLabel: String {
        if let entry = title.resumeEntry, entry.resumable != false { return title.isSeries ? "Resume \(entry.subtitle ?? "")".trimmingCharacters(in: .whitespaces) : "Resume" }
        if title.bookmark?.resumable == true { return "Resume" }
        if title.isSeries, let next = title.nextUpEntry { return "Play \(next.subtitle ?? "next episode")" }
        return "Play"
    }

    private var isFavorite: Bool { favorite ?? title.userData?.isFavorite ?? false }
    private var isPlayed: Bool { played ?? title.userData?.played ?? false }

    private func mark(_ change: @escaping (VoltClient) async throws -> Void) {
        guard let client = model.client else { return }
        problem = nil
        Task {
            do { try await change(client); model.changed() } catch {
                favorite = nil
                played = nil
                problem = model.report(error)
            }
        }
    }

    @ViewBuilder
    private func people(_ name: String, _ credits: [Credit]) -> some View {
        if !credits.isEmpty {
            Shelf(title: name) {
                ForEach(Array(credits.prefix(30).enumerated()), id: \.offset) { _, credit in
                    Card(shape: .person, title: credit.person.name, subtitle: credit.character ?? credit.job, artwork: credit.person.photoUrl) {
                        page = .person(id: credit.person.id)
                    }
                }
            }
        }
    }
}

private struct Episodes: View {
    let title: TitleDetail
    let library: String
    @Environment(AppModel.self) private var model
    @Environment(Theater.self) private var theater
    @State private var chosen: String?
    @State private var season: SeasonDetail?
    @State private var problem: String?
    @State private var held: SeasonDetail.Episode?

    var body: some View {
        VStack(alignment: .leading, spacing: 30) {
            if title.orderedSeasons.count > 1 {
                ScrollView(.horizontal) {
                    HStack(spacing: 20) {
                        ForEach(title.orderedSeasons) { item in
                            Button(item.name) { chosen = item.seasonSlug }.buttonStyle(ActionStyle(chosen: item.seasonSlug == current))
                                .accessibilityAddTraits(item.seasonSlug == current ? .isSelected : [])
                        }
                    }
                    .padding(.vertical, 12)
                }
                .scrollClipDisabled()
                .focusSection()
            }
            if let season {
                Shelf(title: title.orderedSeasons.first { $0.seasonSlug == season.seasonSlug }?.name ?? season.seasonTitle ?? "Episodes") {
                    ForEach(season.episodes) { episode in card(episode) }
                }
                .id(season.seasonSlug)
            } else if let problem { Problem(text: problem) } else if current != nil { ProgressView().frame(height: 300) }
        }
        .task(id: "\(current ?? "") \(model.revision)") {
            guard let current, let client = model.client else { return }
            do { season = try await client.season(library: library, title: title.titleSlug, season: current); problem = nil }
            catch { problem = model.report(error) }
        }
        .confirmationDialog(held.map(name) ?? "", isPresented: Binding(get: { held != nil }, set: { if !$0 { held = nil } }), titleVisibility: .visible, presenting: held) { episode in
            if let ref = episode.playableRef {
                Button("Play from the start") { theater.play(.video(PlayTarget(playableRef: ref, resume: false))) }
            }
            Button(episode.userData?.played == true ? "Mark as unwatched" : "Mark as watched") { toggle(episode) }
            Button("Cancel", role: .cancel) {}
        } message: { Text($0.summary ?? "") }
    }

    /// The season people are in the middle of comes first.
    private var current: String? {
        if let chosen { return chosen }
        let seasons = title.orderedSeasons
        if let entry = title.resumeEntry ?? title.nextUpEntry, let code = entry.subtitle?.range(of: #"S(\d+)"#, options: .regularExpression),
           let number = Int(entry.subtitle![code].dropFirst()), let match = seasons.first(where: { $0.seasonNumber == number }) { return match.seasonSlug }
        return seasons.first?.seasonSlug
    }

    private func name(_ episode: SeasonDetail.Episode) -> String {
        [episode.episodeNumber.map { "\($0)" }, episode.title].compactMap { $0 }.joined(separator: ". ")
    }

    private func card(_ episode: SeasonDetail.Episode) -> some View {
        Card(shape: .wide, title: name(episode), subtitle: durationText(episode.runtimeMs), artwork: episode.imageUrl ?? title.backdropUrl,
             progress: episode.progress, watched: episode.userData?.played == true, hold: { held = episode }) {
            if let ref = episode.playableRef { theater.play(.video(PlayTarget(playableRef: ref, resume: episode.bookmark?.resumable == true))) }
        }
    }

    private func toggle(_ episode: SeasonDetail.Episode) {
        guard let client = model.client else { return }
        Task {
            do { _ = try await client.setPlayed(episode.itemRef, episode.userData?.played != true); model.changed() }
            catch { problem = model.report(error) }
        }
    }
}

struct PersonScreen: View {
    let id: String
    @State private var page: Page?
    @Environment(Theater.self) private var theater

    var body: some View {
        Loader { try await $0.person(id) } content: { person in
            ScrollView {
                VStack(alignment: .leading, spacing: 50) {
                    HStack(alignment: .top, spacing: 50) {
                        Artwork(path: person.photoUrl, name: person.name, width: 300).frame(width: 260, height: 260).clipShape(Circle())
                        VStack(alignment: .leading, spacing: 20) {
                            Text(person.name).font(Theme.title(52))
                            Text(person.biography ?? "").font(.callout).foregroundStyle(Theme.muted).lineLimit(6)
                        }
                    }
                    Shelf(title: "On this server") {
                        ForEach(person.titles) { title in
                            Card(shape: .poster, title: title.title, subtitle: title.character ?? title.job ?? title.year.map(String.init), artwork: title.posterUrl,
                                 hold: { page = .title(library: title.librarySlug, slug: title.titleSlug) }) {
                                theater.play(.title(library: title.librarySlug, slug: title.titleSlug))
                            }
                        }
                    }
                }
                .padding(.vertical, 40)
            }
            .scrollClipDisabled()
        }
        .navigationDestination(item: $page) { PageView(page: $0) }
    }
}
