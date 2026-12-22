import AVFoundation
import AVKit
import MediaPlayer
import WebKit
import XCTest
@testable import Volt

@MainActor
final class NativePlayerTests: XCTestCase {
    func testProfileOnlyClaimsWhatAVPlayerOpens() throws {
        let profile = NativeProfile.make(.init(av1: false, hdr: false, dolbyVision: false, pictureInPicture: true))
        XCTAssertEqual(profile["browserFamily"] as? String, "volt_avplayer")
        XCTAssertEqual(profile["supportedDirectPlayContainers"] as? [String], ["mp4", "m4v", "mov"])
        XCTAssertEqual(profile["supportsManagedHls"] as? Bool, false)
        let codecs = (profile["supportedVideoCodecs"] as? [[String: Any]])?.compactMap { $0["codec"] as? String }
        XCTAssertEqual(codecs, ["h264", "hevc"])
        XCTAssertEqual((profile["supportedDolbyVisionProfiles"] as? [Any])?.count, 0)
        XCTAssertTrue(JSONSerialization.isValidJSONObject(profile))
    }

    func testErrorsKeepTheirMediaErrorMeaning() {
        let http = NSError(domain: "CoreMediaErrorDomain", code: -12938)
        let wrapped = NSError(domain: AVFoundationErrorDomain, code: AVError.Code.unknown.rawValue, userInfo: [NSUnderlyingErrorKey: http])
        XCTAssertEqual(NativeVideo.errorCode(wrapped), 2)
        XCTAssertEqual(NativeVideo.errorCode(URLError(.timedOut)), 2)
        XCTAssertEqual(NativeVideo.errorCode(AVError(.decodeFailed)), 3)
        XCTAssertEqual(NativeVideo.errorCode(nil), 4)
    }

    func testCookiesOnlyGoToTheirServer() throws {
        func cookie(_ domain: String, secure: Bool = false) throws -> HTTPCookie {
            var properties: [HTTPCookiePropertyKey: Any] = [.name: "a", .value: "b", .domain: domain, .path: "/"]
            if secure { properties[.secure] = "TRUE" }
            return try XCTUnwrap(HTTPCookie(properties: properties))
        }
        let media = URL(string: "http://volt.local:7070/media/leases/a/file")!
        XCTAssertTrue(NativeVideo.cookie(try cookie("volt.local"), matches: media))
        XCTAssertFalse(NativeVideo.cookie(try cookie("other.local"), matches: media))
        XCTAssertFalse(NativeVideo.cookie(try cookie("volt.local", secure: true), matches: media))
        XCTAssertTrue(NativeVideo.cookie(try cookie(".example.com"), matches: URL(string: "https://volt.example.com/media/a")!))
        XCTAssertFalse(NativeVideo.cookie(try cookie(".example.com"), matches: URL(string: "https://badexample.com/media/a")!))
    }

    func testPageDescribesTheLockScreen() throws {
        let session = try XCTUnwrap(PageMediaSession(json: """
        {"source":"player","actions":["nexttrack"],"metadata":{"title":"Pilot","artist":"Show","album":"Season 1",
         "artwork":{"url":"http://insecure.example/a.jpg"}}}
        """))
        XCTAssertEqual(session.title, "Pilot")
        XCTAssertEqual(session.actions, ["nexttrack"])
        XCTAssertNil(session.artworkURL)
        let info = NowPlaying.info(session, .init(position: 12, duration: 60, rate: 1.5, playing: false))
        XCTAssertEqual(info[MPMediaItemPropertyArtist] as? String, "Show")
        XCTAssertEqual(info[MPMediaItemPropertyPlaybackDuration] as? Double, 60)
        XCTAssertEqual(info[MPNowPlayingInfoPropertyPlaybackRate] as? Double, 0)
        XCTAssertEqual(info[MPNowPlayingInfoPropertyDefaultPlaybackRate] as? Double, 1.5)
        XCTAssertNil(info[MPNowPlayingInfoPropertyIsLiveStream])
        let live = NowPlaying.info(session, .init(position: 12, duration: nil, rate: 1, playing: true, live: true))
        XCTAssertEqual(live[MPNowPlayingInfoPropertyIsLiveStream] as? Bool, true)
        XCTAssertNil(live[MPMediaItemPropertyPlaybackDuration])
        XCTAssertNil(PageMediaSession(json: "nonsense"))
    }

    func testRefusesMediaFromAnotherServer() {
        let video = NativeVideo()
        video.isServerPage = { $0.host == "volt.local" }
        video.receive("load", ["https://elsewhere.example/film.mp4", 0, -1])
        XCTAssertFalse(video.isActive)
        video.receive("load", ["http://volt.local/film.mp4", 0, -1])
        XCTAssertTrue(video.isActive)
        video.receive("stop", [])
        XCTAssertFalse(video.isActive)
    }

    /// The page waits for "seeked", so a jump that the system cuts short has to report as well.
    func testInterruptedJumpStillReports() async throws {
        let sound = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).wav")
        try Self.silence(seconds: 30).write(to: sound)
        defer { try? FileManager.default.removeItem(at: sound) }
        let webView = WKWebView(frame: .zero)
        webView.loadHTMLString("""
        <script>window.events = []; window.__voltNativeVideo = s => {
          if (s.type !== "timeupdate") events.push(s.type + (s.type === "seeked" ? " " + Math.round(s.positionMs / 1000) : "")) }</script>
        """, baseURL: nil)
        func waitFor(_ event: String) async throws -> [String] {
            var events: [String] = []
            for _ in 0..<150 where !events.contains(event) {
                try await Task.sleep(nanoseconds: 100_000_000)
                events = (try? await webView.evaluateJavaScript("window.events")) as? [String] ?? []
            }
            return events
        }
        for _ in 0..<100 where (try? await webView.evaluateJavaScript("Boolean(window.events)")) as? Bool != true {
            try await Task.sleep(nanoseconds: 100_000_000)
        }
        let video = NativeVideo()
        video.isServerPage = { _ in true }
        video.attach(to: webView)
        video.receive("load", [sound.absoluteString, 0, -1])
        var events = try await waitFor("canplay")
        XCTAssertTrue(events.contains("canplay"), "\(events)")

        let item = try XCTUnwrap(video.surface.playerLayer.player?.currentItem)
        video.receive("seek", [20_000])
        item.cancelPendingSeeks()
        events = try await waitFor("seeked 20")
        XCTAssertTrue(events.contains("seeked 20"), "\(events)")

        // Two jumps in a row: only the newer one reports.
        video.receive("seek", [5_000])
        video.receive("seek", [10_000])
        events = try await waitFor("seeked 10")
        XCTAssertEqual(events.filter { $0.hasPrefix("seeked") }, ["seeked 20", "seeked 10"])
        video.end()
    }

    /// A WAV file: 8,000 samples a second, 8 bits, one channel.
    private static func silence(seconds: Int) -> Data {
        func number<T: FixedWidthInteger>(_ value: T) -> Data { withUnsafeBytes(of: value.littleEndian) { Data($0) } }
        let size = UInt32(seconds * 8_000)
        var file = Data("RIFF".utf8) + number(36 + size) + Data("WAVEfmt ".utf8) + number(UInt32(16))
        file += number(UInt16(1)) + number(UInt16(1)) + number(UInt32(8_000)) + number(UInt32(8_000))
        file += number(UInt16(1)) + number(UInt16(8)) + Data("data".utf8) + number(size)
        return file + Data(repeating: 128, count: Int(size))
    }

    func testAirPlayListOpensFromTheSystemButton() {
        let surface = PlayerSurface(frame: CGRect(x: 0, y: 0, width: 320, height: 180))
        surface.showRoutePicker(for: AVPlayer())
        let picker = surface.subviews.first { $0 is AVRoutePickerView }
        XCTAssertNotNil(picker)
        #if os(iOS)
        XCTAssertTrue(picker?.subviews.contains { $0 is UIButton } == true)
        #else
        XCTAssertTrue(picker?.subviews.contains { $0 is NSButton } == true)
        #endif
    }

    /// The page reads the bridge while it starts, so it has to be there first and answer at once.
    func testPageSeesTheBridge() async throws {
        let configuration = WKWebViewConfiguration()
        configuration.userContentController.addUserScript(WKUserScript(
            source: NativeVideo.bridgeScript(.init(av1: false, hdr: true, dolbyVision: true, pictureInPicture: true)),
            injectionTime: .atDocumentStart, forMainFrameOnly: true))
        let webView = WKWebView(frame: .zero, configuration: configuration)
        webView.loadHTMLString("<script>window.early = JSON.parse(VoltNativeVideo.profile()).supportsHdr</script>", baseURL: nil)
        var early: Any?
        for _ in 0..<100 where early == nil {
            try await Task.sleep(nanoseconds: 100_000_000)
            early = try? await webView.evaluateJavaScript("window.early")
        }
        XCTAssertEqual(early as? Bool, true)
        let features = try await webView.evaluateJavaScript("JSON.parse(VoltNativeVideo.features()).fullscreen")
        XCTAssertEqual(features as? Bool, true)
    }
}
