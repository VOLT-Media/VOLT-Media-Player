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
