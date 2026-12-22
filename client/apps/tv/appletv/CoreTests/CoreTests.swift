import XCTest
@testable import VoltTVCore

final class CoreTests: XCTestCase {
    func testReadsSubtitles() {
        let cues = SubtitleCue.parse("""
        \u{FEFF}WEBVTT\r
        \r
        STYLE\r
        ::cue { color: red }\r
        \r
        1\r
        00:01.500 --> 00:03.000 line:10%\r
        <i>Quiet</i> &amp; <b>loud</b>\r
        second line\r
        \r
        01:00:00,000 --> 01:00:02,000\r
        {\\an8}Up <c.yellow>here</c>\r
        \r
        00:09.000 --> 00:08.000\r
        backwards\r
        \r
        nonsense --> 00:08.000\r
        broken
        """)
        XCTAssertEqual(cues.count, 2)
        XCTAssertEqual(cues[0].startMs, 1500)
        XCTAssertTrue(cues[0].atTop)
        XCTAssertEqual(cues[0].lines, [[.init(text: "Quiet", italic: true), .init(text: " & "), .init(text: "loud", bold: true)],
                                       [.init(text: "second line")]])
        XCTAssertEqual(cues[1].startMs, 3_600_000)
        XCTAssertEqual(cues[1].lines, [[.init(text: "Up "), .init(text: "here")]])
        XCTAssertTrue(cues[1].atTop)
        XCTAssertEqual(SubtitleCue.at(1500, in: cues).count, 1)
        XCTAssertTrue(SubtitleCue.at(3000, in: cues).isEmpty)
        XCTAssertTrue(SubtitleCue.parse("").isEmpty)
        XCTAssertTrue(SubtitleCue.parse("-->").isEmpty)
    }

    func testQualityOnlyLowersWhatTheDeviceCanDo() {
        let profile = JSONValue.object(["maxWidth": .int(1920), "maxHeight": .int(1080), "maxBitrateBps": .null,
                                        "supportedDirectPlayContainers": .array([.string("mp4")])])
        XCTAssertEqual(Quality.auto.limit(profile), profile)
        guard case .object(let uhd) = Quality.uhd.limit(profile), case .object(let sd) = Quality.sd.limit(profile),
              case .object(let converted) = Quality.convert.limit(profile) else { return XCTFail("not an object") }
        XCTAssertEqual(uhd["maxHeight"], .int(1080))
        XCTAssertEqual(uhd["maxBitrateBps"], .int(40_000_000))
        XCTAssertEqual(sd["maxHeight"], .int(480))
        XCTAssertEqual(converted["supportedDirectPlayContainers"], .array([]))
    }

    private func audio(_ index: Int, _ language: String, _ isDefault: Bool = false, title: String? = nil) -> AudioTrack {
        AudioTrack(streamIndex: index, codec: "aac", language: language, channels: 2, isDefault: isDefault, title: title)
    }
    private func text(_ index: Int, _ language: String, forced: Bool = false, sdh: Bool = false, convert: Bool = false) -> SubtitleTrack {
        SubtitleTrack(streamIndex: index, codec: "srt", language: language, isDefault: false, isForced: forced, isSdh: sdh, title: nil,
                      status: "READY", requiresTranscode: convert, deliveryUrl: nil)
    }

    func testPicksTracksLikeTheWebPlayer() {
        let decision = PlaybackDecision(recommendedMethod: "DIRECT_FILE",
            audioTracks: [audio(1, "eng", true), audio(2, "fre", title: "Commentary"), audio(3, "fra")],
            subtitleTracks: [text(4, "eng", convert: true), text(5, "eng", forced: true), text(6, "eng", sdh: true), text(7, "en"), text(8, "fre")])
        func pick(_ saved: [String: String]) -> [Int?] {
            let tracks = PlayerPreferences(saved).tracks(decision)
            return [tracks.audio, tracks.subtitle]
        }
        XCTAssertEqual(pick([:]), [nil, nil])
        XCTAssertEqual(pick(["audioLanguage": "fr"]), [3, nil])
        XCTAssertEqual(pick(["audioLanguage": "en", "subtitleMode": "foreign"]), [nil, 5])
        XCTAssertEqual(pick(["audioLanguage": "ja", "subtitleMode": "foreign", "subtitleLanguage": "fr"]), [nil, 8])
        XCTAssertEqual(pick(["subtitleMode": "always", "subtitleLanguage": "en"]), [nil, 7])
        XCTAssertEqual(pick(["subtitleMode": "nonsense", "audioLanguage": "???"]), [nil, nil])
    }

    func testReadsSavedPreferences() {
        let preferences = PlayerPreferences(["subtitleSize": "huge", "subtitleLanguage": "", "skipIntros": "always",
                                             "subtitleOffsets": #"{"file:3":1500}"#])
        XCTAssertEqual(preferences.size, .huge)
        XCTAssertNil(preferences.subtitleLanguage)
        XCTAssertTrue(preferences.skipIntrosAlways)
        XCTAssertEqual(preferences.offsetMs(source: "file", track: 3), 1500)
        XCTAssertEqual(preferences.offsetMs(source: nil, track: 3), 0)
    }

    private func entry(_ ref: String, resumable: Bool? = nil) -> WatchEntry {
        WatchEntry(playableRef: ref, itemKind: "EPISODE", itemId: ref, librarySlug: "shows", titleSlug: "show", title: "Show", playableTitle: "Part",
                   subtitle: nil, posterUrl: nil, backdropUrl: nil, positionMs: nil, runtimeMs: nil, resumable: resumable)
    }

    func testWhatOKPlays() {
        let saved = Bookmark(positionMs: 5, runtimeMs: 10, resumable: true)
        XCTAssertEqual(PlayTarget(playableRef: "film", bookmark: nil, resumeEntry: entry("e2", resumable: true), nextUpEntry: entry("e3")),
                       PlayTarget(playableRef: "e2", resume: true))
        XCTAssertEqual(PlayTarget(playableRef: "film", bookmark: saved, resumeEntry: nil, nextUpEntry: nil), PlayTarget(playableRef: "film", resume: true))
        XCTAssertEqual(PlayTarget(playableRef: nil, bookmark: nil, resumeEntry: nil, nextUpEntry: entry("e3")), PlayTarget(playableRef: "e3", resume: false))
        XCTAssertNil(PlayTarget(playableRef: nil, bookmark: nil, resumeEntry: nil, nextUpEntry: nil))
    }

    func testPlaylistKeepsItsOrderAndRepeats() throws {
        let list = try JSONDecoder().decode(SavedListDetail.self, from: Data("""
        {"id":"1","name":"Mix","items":[{"id":"a","itemId":"2"},{"id":"b","itemId":"1"},{"id":"c","itemId":"2"},{"id":"d","itemId":"gone"}],
         "titles":[{"itemId":"1","kind":"MOVIE","title":"One","librarySlug":"f","titleSlug":"one"},
                   {"itemId":"2","kind":"MOVIE","title":"Two","librarySlug":"f","titleSlug":"two"}]}
        """.utf8))
        XCTAssertEqual(list.rows.map(\.title.title), ["Two", "One", "Two"])
        XCTAssertEqual(list.rows.map(\.id), ["a", "b", "c"])
    }

    func testOnlyTheServerItselfGetsTheTokens() {
        let client = VoltClient(origin: URL(string: "http://192.168.1.5:7070")!, device: .init(clientDeviceId: "tv", name: "TV", platform: "tvos"))
        XCTAssertTrue(client.isOwn(client.resolve("/artwork/x")!))
        for other in ["https://image.example.com/a.jpg", "http://192.168.1.5:7071/a", "https://192.168.1.5:7070/a", "//evil.example/a"] {
            XCTAssertFalse(client.isOwn(client.resolve(other)!), other)
        }
    }
}
