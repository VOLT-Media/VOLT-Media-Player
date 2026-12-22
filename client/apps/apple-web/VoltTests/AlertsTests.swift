import XCTest
@testable import Volt

@MainActor
final class AlertsTests: XCTestCase {
    private var defaults: UserDefaults!

    override func setUp() async throws {
        defaults = UserDefaults(suiteName: "AlertsTests")
        defaults.removePersistentDomain(forName: "AlertsTests")
        defaults.set("http://127.0.0.1:7070", forKey: "voltAlertsServer")
        defaults.set("key", forKey: "voltAlertsKey")
    }

    private func alerts(_ answer: @escaping (URLRequest, [String: Any]) -> (Int, String)) -> Alerts {
        StubServer.answer = answer
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [StubServer.self]
        return Alerts(defaults: defaults, session: URLSession(configuration: configuration))
    }

    private func body(_ ids: String...) -> String {
        let alerts = ids.map { #"{"id":"\#($0)","kind":"new_episodes","group":"series:1","title":"New episode of Dark","body":"","link":"/player/open/series:1","read":false,"updatedAtMs":1}"# }
        return #"{"notifications":[\#(alerts.joined(separator: ","))]}"#
    }

    func testShowsEachAlertOnceAndTellsTheServer() async {
        var shown: [[String]] = []
        let alerts = alerts { request, question in
            XCTAssertEqual(request.url?.absoluteString, "http://127.0.0.1:7070/api/volt/notifications/feed")
            XCTAssertEqual(question["token"] as? String, "key")
            shown.append(question["shown"] as? [String] ?? [])
            return (200, self.body("a", "b"))
        }
        let first = await alerts.collect()
        XCTAssertEqual(first?.map(\.id), ["a", "b"])
        XCTAssertEqual(first?.first?.title, "New episode of Dark")
        // The same answer again, as after a lost connection, shows nothing twice.
        let second = await alerts.collect()
        XCTAssertEqual(second, [])
        XCTAssertEqual(shown, [[], ["a", "b"]])
    }

    func testStopsOnceSignedOutButNotWhenTheServerIsAway() async {
        var status = 503
        let alerts = alerts { _, _ in (status, "{}") }
        // Nil has the app ask again soon.
        let away = await alerts.collect()
        XCTAssertNil(away)
        XCTAssertEqual(defaults.string(forKey: "voltAlertsKey"), "key")
        status = 401
        _ = await alerts.collect()
        XCTAssertNil(defaults.string(forKey: "voltAlertsKey"))
    }

    func testAlertsEndWithTheirServer() {
        let alerts = alerts { _, _ in (200, "{}") }
        alerts.isServerPage = { $0.host == "127.0.0.1" }
        alerts.serverOpened()
        XCTAssertNotNil(defaults.string(forKey: "voltAlertsKey"))
        alerts.isServerPage = { $0.host == "other.local" }
        alerts.serverOpened()
        XCTAssertNil(defaults.string(forKey: "voltAlertsKey"))
    }

    func testOnlyOpensPagesOfTheServer() {
        XCTAssertEqual(Alerts.checkedLink("/player/open/series:1"), "/player/open/series:1")
        XCTAssertEqual(Alerts.checkedLink("/admin/tasks"), "/admin/tasks")
        for link in ["https://example.com", "//example.com/player/", "/player/../graphql", "/graphql", ""] {
            XCTAssertNil(Alerts.checkedLink(link), link)
        }
        XCTAssertNil(Alerts.checkedLink(nil))
    }
}

private final class StubServer: URLProtocol {
    nonisolated(unsafe) static var answer: ((URLRequest, [String: Any]) -> (Int, String))?

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        // The body reaches a protocol as a stream.
        var data = Data()
        if let stream = request.httpBodyStream {
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while case let count = stream.read(&buffer, maxLength: buffer.count), count > 0 { data.append(contentsOf: buffer[..<count]) }
            stream.close()
        }
        let question = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
        let (status, body) = Self.answer?(request, question) ?? (500, "")
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: nil, headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}
