import XCTest
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
@testable import VoltTVCore

/// Everything the app asks a server, against a real one started by tools/test_server.py.
/// Set VOLT_TEST_SERVER to its address to run these.
final class ServerTests: XCTestCase {
    private var origin: URL!
    private var phone: URL!

    override func setUpWithError() throws {
        guard let address = ProcessInfo.processInfo.environment["VOLT_TEST_SERVER"] else { throw XCTSkip("VOLT_TEST_SERVER is not set") }
        origin = URL(string: address)
        phone = URL(string: "http://127.0.0.1:\(origin.port! + 1)")
    }

    private final class Saved: @unchecked Sendable {
        private let lock = NSLock()
        private var all: [Account] = []
        func add(_ account: Account) { lock.withLock { all.append(account) } }
        var accounts: [Account] { lock.withLock { all } }
    }

    private func device() -> DeviceRegistration {
        DeviceRegistration(clientDeviceId: "test-\(UUID().uuidString)", name: "Télé \"du\" salon", platform: "tvos")
    }

    private func signedIn(_ saved: Saved = Saved()) async throws -> VoltClient {
        let client = VoltClient(origin: origin, device: device(), accountChanged: { saved.add($0) })
        let answer = try await client.requestAuthorization()
        XCTAssertEqual(answer.state, "APPROVED")
        _ = try await client.signIn(username: "sofa", password: "apple-tv-test")
        return client
    }

    /// AVFoundation's answers on an Apple TV 4K, which this computer can't ask for.
    private let profile = try! JSONDecoder().decode(JSONValue.self, from: Data("""
    {"browserFamily":"volt_avplayer","browserVersion":"avfoundation","supportedDirectPlayContainers":["mp4","m4v","mov"],
     "supportedVideoCodecs":[{"codec":"h264","profiles":["baseline","main","high"],"maxLevel":null}],
     "supportedAudioCodecs":[{"codec":"aac","maxChannels":8}],"supportsNativeHls":true,"supportsManagedHls":false,
     "supportsTextSubtitles":true,"supportsImageSubtitles":false,"supportsHdr":false,"supportsDolbyVision":false,
     "maxWidth":3840,"maxHeight":2160,"supportsHlsFmp4":true}
    """.utf8))

    func testConnectingAndSigningIn() async throws {
        let saved = Saved()
        let client = VoltClient(origin: origin, device: device(), accountChanged: { saved.add($0) })
        let before = try await client.handshake()
        XCTAssertEqual(before.clientAuthorization, "required")
        do {
            _ = try await client.signIn(username: "sofa", password: "apple-tv-test")
            XCTFail("signed in without approval")
        } catch { XCTAssertEqual(error as? VoltError, .notApproved) }
        _ = try await client.requestAuthorization()
        let after = try await client.handshake()
        XCTAssertEqual(after.clientAuthorization, "approved")
        do {
            _ = try await client.signIn(username: "sofa", password: "wrong")
            XCTFail("wrong password accepted")
        } catch { XCTAssertTrue(error.localizedDescription.contains("don’t match"), error.localizedDescription) }

        // A code approved on a phone, as the QR code does.
        let code = try await client.startQuickConnect()
        XCTAssertEqual(code.code.count, 6)
        let waiting = try await client.quickConnectStatus(code.secret)
        XCTAssertEqual(waiting?.authenticated, false)
        var approve = URLRequest(url: URL(string: "/approve?code=\(code.code)", relativeTo: phone)!)
        approve.httpMethod = "POST"
        _ = try await URLSession.shared.data(for: approve)
        let approved = try await client.quickConnectStatus(code.secret)
        XCTAssertEqual(approved?.authenticated, true)
        let account = try await client.signIn(quickConnect: code.secret)
        XCTAssertEqual(account.username, "sofa")
        let expired = try await client.quickConnectStatus(code.secret)
        XCTAssertNil(expired)

        // The app closes and opens again: the saved token works, once, and is replaced.
        let token = await client.clientToken
        let again = VoltClient(origin: origin, device: client.device, clientToken: token, account: account, accountChanged: { saved.add($0) })
        async let home = again.home()
        async let libraries = again.libraries()
        async let shows = again.library("shows", offset: 0)
        let answers = try await (home, libraries, shows)
        XCTAssertEqual(Set(answers.1.map(\.slug)), ["films", "shows"])
        XCTAssertEqual(saved.accounts.count, 2, "several requests at once must share one refresh")
        XCTAssertNotEqual(saved.accounts.last?.refreshToken, account.refreshToken)
        await again.signOut()
        do {
            _ = try await again.home()
            XCTFail("still signed in")
        } catch { XCTAssertEqual(error as? VoltError, .signedOut) }
    }

    func testSpentSignInAsksForANewOne() async throws {
        let client = try await signedIn()
        let account = await client.account!
        let token = await client.clientToken
        let bad = Account(userId: account.userId, username: "sofa", displayName: "Sofa", refreshToken: "spent")
        let stale = VoltClient(origin: origin, device: client.device, clientToken: token, account: bad)
        do {
            _ = try await stale.home()
            XCTFail("a spent token worked")
        } catch { XCTAssertEqual(error as? VoltError, .signedOut) }
    }

    func testTokensDoNotFollowARedirect() async throws {
        let client = VoltClient(origin: phone, device: device(), clientToken: "secret")
        let (_, response) = try await client.file("/moved")
        XCTAssertEqual(response.statusCode, 302)
    }

    func testAddressesThatAreNotVolt() async throws {
        let nobody = VoltClient(origin: URL(string: "http://127.0.0.1:9")!, device: device())
        do { _ = try await nobody.handshake(); XCTFail("answered") } catch { XCTAssertEqual(error as? VoltError, .offline) }
        let other = VoltClient(origin: phone, device: device())
        do { _ = try await other.handshake(); XCTFail("accepted") } catch { XCTAssertEqual(error as? VoltError, .notVolt) }
    }

    func testBrowsing() async throws {
        let client = try await signedIn()
        let home = try await client.home()
        XCTAssertFalse(home.isEmpty)
        let films = try await client.library("films", offset: 0)
        XCTAssertEqual(films.totalCount, 11)
        let past = try await client.library("films", offset: 60)
        XCTAssertTrue(past.items.isEmpty)
        let found = try await client.search("night")
        XCTAssertEqual(found.libraries.flatMap(\.items).map(\.title), ["Night Train"])

        let card = try XCTUnwrap(films.items.first { $0.title == "Direct Film" })
        let (data, response) = try await client.file(try XCTUnwrap(card.posterUrl))
        XCTAssertEqual(response.statusCode, 200)
        XCTAssertGreaterThan(data.count, 500)
        let loaded = try await client.title(library: "shows", title: "night-train")
        let show = try XCTUnwrap(loaded)
        XCTAssertTrue(show.isSeries)
        XCTAssertEqual(show.orderedSeasons.map(\.episodeCount), [3])
        let season = try await client.season(library: "shows", title: "night-train", season: show.seasons[0].seasonSlug)
        XCTAssertEqual(season?.episodes.compactMap(\.episodeNumber), [1, 2, 3])
        let target = try await client.playTarget(library: "shows", title: "night-train")
        XCTAssertEqual(target?.playableRef, season?.episodes.first?.playableRef)
        let people = try await client.searchPeople("nobody")
        XCTAssertTrue(people.isEmpty)
        let missing = try await client.title(library: "shows", title: "no-such-show")
        XCTAssertNil(missing)
        _ = try await client.credits(show.titleId)
        _ = try await client.savedLists()
        let nobody = try? await client.person("nobody")
        XCTAssertNil(nobody ?? nil)

        let added = try await client.setFavorite(card.titleRef, true)
        XCTAssertTrue(added.isFavorite)
        let mine = try await client.search("", favoritesOnly: true)
        XCTAssertEqual(mine.libraries.flatMap(\.items).map(\.title), ["Direct Film"])
        _ = try await client.setFavorite(card.titleRef, false)
        let watched = try await client.setPlayed(card.titleRef, true)
        XCTAssertTrue(watched.played)
        _ = try await client.setPlayed(card.titleRef, false)
    }

    func testWatchingAChannel() async throws {
        let client = try await signedIn()
        let guide = try await client.liveTv(guide: true)
        XCTAssertTrue(guide.enabled)
        XCTAssertEqual(guide.channels.map(\.name), ["Test Channel 1", "Test Channel 2"])
        XCTAssertEqual(guide.channels[0].program(at: Date())?.title, "Program 1 on 1")
        XCTAssertEqual(guide.channels[0].next(after: Date())?.title, "Program 2 on 1")
        // The second channel follows as soon as the first is let go, on a tuner that shows one at a time.
        for channel in guide.channels {
            let live = try await client.startLiveTv(channel.id)
            try await client.waitForStream(live.streamUrl)
            await client.stopLiveTv(live.id)
        }
    }

    func testPlayingAFileAsItIs() async throws {
        let client = try await signedIn()
        let films = try await client.library("films", offset: 0)
        let ref = try XCTUnwrap(films.items.first { $0.title == "Direct Film" }?.playableRef)
        let start = try await client.start(ref, profile: profile, audio: nil, subtitle: nil, positionMs: 0)
        XCTAssertTrue(start.isDirect)
        let path = try XCTUnwrap(start.path)

        // AVPlayer fetches the file itself, and has only the cookie to show for it.
        var request = URLRequest(url: client.resolve(path)!)
        request.setValue("bytes=0-99", forHTTPHeaderField: "Range")
        let refused = try await URLSession(configuration: .ephemeral).data(for: request).1 as? HTTPURLResponse
        XCTAssertNotEqual(refused?.statusCode, 206)
        let cookies = await client.mediaCookies()
        request.allHTTPHeaderFields?.merge(HTTPCookie.requestHeaderFields(with: cookies)) { $1 }
        let (bytes, response) = try await URLSession(configuration: .ephemeral).data(for: request)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 206)
        XCTAssertEqual(bytes.count, 100)

        let open = try await client.report(session: start.session.id, positionMs: 60_000, paused: false)
        XCTAssertTrue(open)
        await client.end(session: start.session.id, positionMs: 60_000)
        let closed = try await client.report(session: start.session.id, positionMs: 61_000, paused: false)
        XCTAssertFalse(closed)
        let playable = try await client.playable(ref)
        XCTAssertEqual(playable?.bookmark, Bookmark(positionMs: 60_000, runtimeMs: playable?.bookmark?.runtimeMs, resumable: true))
        let home = try await client.home()
        XCTAssertEqual(home.continueWatching.first?.playableRef, ref)
        XCTAssertEqual(home.continueWatching.first?.progress ?? 0, 0.5, accuracy: 0.02)
    }

    func testPlayingAStream() async throws {
        let client = try await signedIn()
        let films = try await client.library("films", offset: 0)
        let ref = try XCTUnwrap(films.items.first { $0.title == "Streamed Film" }?.playableRef)
        let decision = try await client.decision(ref, profile: profile)
        XCTAssertEqual(decision.audioTracks.map(\.language), ["eng", "fre"])
        let tracks = PlayerPreferences(["audioLanguage": "fr", "subtitleMode": "always", "subtitleLanguage": "en"]).tracks(decision)
        XCTAssertEqual(tracks.audio, decision.audioTracks[1].streamIndex)
        XCTAssertEqual(tracks.subtitle, decision.subtitleTracks[0].streamIndex)

        let start = try await client.start(ref, profile: profile, audio: tracks.audio, subtitle: nil, positionMs: 30_000)
        XCTAssertFalse(start.isDirect)
        XCTAssertEqual(start.lease.mediaTimeOriginMs, 0, "the stream must run on the film's own clock")
        let variant = try XCTUnwrap(start.delivery.variantManifestUrl)
        XCTAssertTrue(variant.hasSuffix("native-vod.m3u8"), variant)
        let master = try XCTUnwrap(start.path)
        try await client.waitForStream(master)
        let (playlist, _) = try await client.file(master)
        XCTAssertFalse(String(decoding: playlist, as: UTF8.self).contains("SUBTITLES"), "the system would show its own subtitles menu too")
        let (manifest, _) = try await client.file(variant)
        let seconds = String(decoding: manifest, as: UTF8.self).components(separatedBy: "#EXTINF:").dropFirst()
            .compactMap { Double($0.prefix { $0 != "," }) }.reduce(0, +)
        XCTAssertEqual(seconds, 60, accuracy: 1)

        let cues = try await client.subtitles(try XCTUnwrap(start.subtitleTracks[0].deliveryUrl))
        XCTAssertEqual(cues.count, 14)
        XCTAssertEqual(Double(cues[1].startMs), 4000, accuracy: 100)
        XCTAssertEqual(cues[1].lines, [[.init(text: "Line 2", italic: true), .init(text: " of the test")]])
        await client.end(session: start.session.id, positionMs: 0)
    }

    func testAnAdministratorStopsAStream() async throws {
        let client = try await signedIn()
        let films = try await client.library("films", offset: 0)
        let ref = try XCTUnwrap(films.items.first { $0.title == "Extra Film 09" }?.playableRef)
        let start = try await client.start(ref, profile: profile, audio: nil, subtitle: nil, positionMs: 0)
        var stop = URLRequest(url: URL(string: "/stop?message=Bedtime", relativeTo: phone)!)
        stop.httpMethod = "POST"
        _ = try await URLSession.shared.data(for: stop)
        do {
            _ = try await client.report(session: start.session.id, positionMs: 1000, paused: false)
            XCTFail("the stream went on")
        } catch { XCTAssertEqual((error as? VoltError)?.administratorStop, "The person who runs this server stopped it and said: “Bedtime”") }
    }

    func testEpisodesFollowEachOther() async throws {
        let client = try await signedIn()
        let target = try await client.playTarget(library: "shows", title: "night-train")
        let loaded = try await client.playable(try XCTUnwrap(target).playableRef)
        let first = try XCTUnwrap(loaded)
        XCTAssertNotNil(first.nextUpEntry?.playableRef ?? first.nextPlayableRef)
        XCTAssertEqual(MediaSegment.from(first.chapters).map(\.skipLabel), ["Skip intro"])
        _ = await client.segments(first.itemId)
    }

    func testPreferencesKeepWhatOtherAppsSaved() async throws {
        let client = try await signedIn()
        try await client.savePreferences(["subtitleSize": "large", "somethingNewer": "kept"])
        try await client.savePreferences(["subtitleMode": "always"])
        let preferences = try await client.loadPreferences()
        XCTAssertEqual(preferences.size, .large)
        XCTAssertEqual(preferences.mode, .always)
        try await client.savePreferences(["subtitleSize": "medium", "subtitleMode": "off"])
    }
}
