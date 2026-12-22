import XCTest

/// Drives the app with the remote, the only way anyone can, against tools/test_server.py on this computer.
@MainActor
final class RemoteTests: XCTestCase {
    private let app = XCUIApplication()
    private let remote = XCUIRemote.shared
    private let server = "http://127.0.0.1:7199"

    /// Left open by tests that closed the app while it was playing.
    private var earlier: Set<String> = []

    override func setUp() async throws {
        continueAfterFailure = false
        earlier = Set(try allSessions().map(\.id))
    }

    override func tearDown() async throws { screenshot("end") }

    // MARK: Signing in

    func testSigningInWithAPhoneAndStayingSignedIn() throws {
        open(reset: true)
        try approveCode()
        XCTAssertTrue(card("Direct Film").waitForExistence(timeout: 20))
        screenshot("home")
        open(reset: false)
        XCTAssertTrue(card("Direct Film").waitForExistence(timeout: 20), "the sign-in was not kept")
    }

    func testSigningInWithAPasswordAndOutAgain() throws {
        open(reset: true)
        press(.right, until: button("Use a password"))
        remote.press(.select)
        type("sofa", into: app.textFields["username"])
        type("wrong", into: app.secureTextFields["password"])
        press(.down, until: button("Sign in"))
        remote.press(.select)
        XCTAssertTrue(app.staticTexts["problem"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["problem"].label.contains("don’t match"))
        screenshot("password")
        press(.up, until: app.secureTextFields["password"])
        type("apple-tv-test", into: app.secureTextFields["password"])
        press(.down, until: button("Sign in"))
        remote.press(.select)
        XCTAssertTrue(card("Direct Film").waitForExistence(timeout: 20))

        openTab("Settings")
        press(.down, until: button("Sign out"))
        screenshot("settings")
        remote.press(.select)
        XCTAssertTrue(button("Cancel").waitForExistence(timeout: 5), "signing out did not ask first")
        sleep(1)
        screenshot("sign-out")
        remote.press(.right)
        remote.press(.select)
        XCTAssertTrue(app.staticTexts["quickConnectCode"].waitForExistence(timeout: 10))
        open(reset: false)
        XCTAssertTrue(app.staticTexts["quickConnectCode"].waitForExistence(timeout: 20), "signed in again after signing out")
    }

    func testAServerThatIsOffSaysSo() {
        app.launchArguments = ["-voltReset", "YES", "-voltServerAddress", "http://127.0.0.1:9"]
        app.launch()
        XCTAssertTrue(button("Try again").waitForExistence(timeout: 20))
        press(.right, until: button("Use another server"))
        remote.press(.select)
        XCTAssertTrue(app.textFields["serverAddress"].waitForExistence(timeout: 5))
        screenshot("connect")
        // The keyboard starts with the old address in it.
        press(.down, until: button("Connect"))
        remote.press(.select)
        XCTAssertTrue(app.staticTexts["problem"].waitForExistence(timeout: 20))
    }

    // MARK: Watching

    func testPlayingAFilmAndComingBackToIt() throws {
        try signIn()
        let film = card("Direct Film")
        press(.down, .right, until: film)
        remote.press(.select)
        let playing = try session(where: { $0.method == "DIRECT_FILE" && !$0.paused })
        XCTAssertFalse(playing.ref.isEmpty)
        sleep(6)
        screenshot("film")
        remote.press(.playPause)
        let paused = try session(where: { $0.paused })
        XCTAssertGreaterThan(paused.position, 3000)
        remote.press(.playPause)
        _ = try session(where: { !$0.paused })
        remote.press(.right)
        sleep(1)
        remote.press(.playPause)
        let skipped = try session(where: { $0.paused && $0.position > paused.position })
        XCTAssertGreaterThan(skipped.position, paused.position + 8000, "right did not skip ahead 10 seconds")
        leavePlayer(until: film)
        try stopped(playing.ref)
        XCTAssertTrue(film.hasFocus, "Back did not return to the film")
    }

    func testDetailsAndBack() throws {
        try signIn()
        let film = card("Extra Film 05")
        openTab("Films")
        press(.down, .right, until: film)
        screenshot("library")
        remote.press(.select, forDuration: 1.2)
        let play = app.buttons["play"]
        XCTAssertTrue(play.waitForExistence(timeout: 10))
        wait("Play has the focus") { play.hasFocus }
        screenshot("details")
        press(.right, until: button("Add to My List"))
        remote.press(.select)
        XCTAssertTrue(button("Remove from My List").waitForExistence(timeout: 10))
        remote.press(.menu)
        wait("the film has the focus again") { film.exists && film.hasFocus }
        openTab("My lists")
        XCTAssertTrue(film.waitForExistence(timeout: 10))
        screenshot("lists")
    }

    func testAStreamWithSubtitles() throws {
        try ask("preferences?subtitleMode=always&subtitleLanguage=en", post: true)
        defer { _ = try? ask("preferences?subtitleMode=off&subtitleLanguage=", post: true) }
        try signIn()
        openTab("Films")
        press(.down, .right, until: card("Streamed Film"))
        remote.press(.playPause)
        _ = try session(where: { $0.method != "DIRECT_FILE" && !$0.paused }, timeout: 60)
        let line = app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'of the test'")).firstMatch
        XCTAssertTrue(line.waitForExistence(timeout: 30), "no subtitles")
        screenshot("subtitles")
        remote.press(.select)
        sleep(1)
        screenshot("controls")
        leavePlayer(until: card("Streamed Film"))
    }

    func testAnEpisodeItsIntroAndTheNextOne() throws {
        try signIn()
        openTab("Shows")
        press(.down, until: card("Night Train"))
        remote.press(.select, forDuration: 1.2)
        XCTAssertTrue(app.buttons["play"].waitForExistence(timeout: 10))
        press(.down, until: card("1. Part 1"))
        screenshot("episodes")
        remote.press(.select)
        let first = try session(where: { !$0.paused })
        // The system's player keeps this button out of a test's sight, so press it and see where the episode goes.
        // It is offered from 4 to 20 seconds in.
        sleep(8)
        screenshot("intro")
        let before = try XCTUnwrap(sessions().first { $0.ref == first.ref })
        XCTAssertLessThan(before.position, 15_000)
        remote.press(.select)
        sleep(1)
        // Pausing tells the server the place at once, well before the intro would have ended by itself.
        remote.press(.playPause)
        let skipped = try session(where: { $0.paused && $0.ref == first.ref }, timeout: 5)
        XCTAssertGreaterThanOrEqual(skipped.position, 20_000, "the intro was not skipped")
        remote.press(.playPause)
        XCTAssertTrue(app.buttons["playNext"].waitForExistence(timeout: 40))
        screenshot("up-next")
        // Nobody presses anything, and the next one starts.
        let second = try session(where: { $0.ref != first.ref }, timeout: 30)
        XCTAssertFalse(second.ref.isEmpty)
        leavePlayer(until: card("2. Part 2"), mustHaveFocus: false)
    }

    func testChannels() throws {
        try signIn()
        openTab("Live TV")
        let channel = app.buttons["channel.Test Channel 1"]
        press(.down, until: channel)
        screenshot("live")
        remote.press(.select)
        sleep(15)
        XCTAssertFalse(app.staticTexts["problem"].exists, app.staticTexts["problem"].exists ? app.staticTexts["problem"].label : "")
        screenshot("channel")
        leavePlayer(until: channel)
    }

    func testSearch() throws {
        try signIn()
        openTab("Search")
        let field = app.searchFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        remote.press(.down)
        sleep(1)
        app.typeText("night")
        XCTAssertTrue(card("Night Train").waitForExistence(timeout: 15))
        screenshot("search")
    }

    // MARK: Steps

    private func open(reset: Bool) {
        app.launchArguments = ["-voltServerAddress", server] + (reset ? ["-voltReset", "YES"] : [])
        app.launch()
    }

    private func signIn() throws {
        open(reset: true)
        try approveCode()
        XCTAssertTrue(card("Direct Film").waitForExistence(timeout: 20))
    }

    private func approveCode() throws {
        let code = app.staticTexts["quickConnectCode"]
        XCTAssertTrue(code.waitForExistence(timeout: 30))
        wait("a sign-in code") { code.label.contains { $0.isNumber } }
        screenshot("code")
        try ask("approve?code=\(code.label.filter(\.isNumber))", post: true)
    }

    private func card(_ title: String) -> XCUIElement { app.descendants(matching: .any)["card.\(title)"].firstMatch }
    private func button(_ title: String) -> XCUIElement { app.buttons[title].firstMatch }

    private func openTab(_ name: String) {
        let tab = app.tabBars.buttons[name]
        XCTAssertTrue(tab.waitForExistence(timeout: 10), "no \(name) tab")
        for _ in 0..<12 where !app.tabBars.buttons.allElementsBoundByIndex.contains(where: \.hasFocus) { remote.press(.up) }
        for direction in [XCUIRemote.Button.right, .left] {
            for _ in 0..<8 where !tab.hasFocus { remote.press(direction) }
        }
        XCTAssertTrue(tab.hasFocus, "\(name) could not be reached")
        sleep(1)
    }

    /// Presses the first direction to get into a row, then the second to get along it.
    private func press(_ first: XCUIRemote.Button, _ second: XCUIRemote.Button? = nil, until element: XCUIElement) {
        XCTAssertTrue(element.waitForExistence(timeout: 15), "\(element) is not on the screen")
        for step in 0..<24 {
            if focused(element) { return }
            let level = second == nil || step == 0 ? nil : app.descendants(matching: .any).matching(NSPredicate(format: "hasFocus == true"))
                .allElementsBoundByIndex.first { abs($0.frame.midY - element.frame.midY) < 60 }
            if let second, let level {
                // The focus can land anywhere in the row, also past the element.
                remote.press(second == .right && element.frame.midX < level.frame.midX ? .left : second)
            } else { remote.press(first) }
            usleep(300_000)
        }
        XCTAssertTrue(focused(element), "\(element) could not be reached")
    }

    /// In a list, the row has the focus and not the button in it.
    private func focused(_ element: XCUIElement) -> Bool {
        if element.hasFocus { return true }
        let middle = CGPoint(x: element.frame.midX, y: element.frame.midY)
        return app.cells.matching(NSPredicate(format: "hasFocus == true")).allElementsBoundByIndex.contains { $0.frame.contains(middle) }
    }

    private func type(_ text: String, into field: XCUIElement) {
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        if !field.hasFocus { press(field.identifier == "username" ? .up : .down, until: field) }
        remote.press(.select)
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        app.typeText(text)
        remote.press(.menu)
        wait("the keyboard to close") { !self.app.keyboards.firstMatch.exists }
    }

    /// Back first hides the controls, if they are showing.
    private func leavePlayer(until element: XCUIElement, mustHaveFocus: Bool = true) {
        for _ in 0..<4 {
            remote.press(.menu)
            sleep(2)
            if mustHaveFocus ? element.exists && element.hasFocus : element.exists { return }
        }
        XCTFail("Back did not leave the player for \(element)")
    }

    // MARK: What the server sees

    private struct Unseen: Error, CustomStringConvertible { let description: String }
    private struct Session { let id: String; let ref: String; let method: String; let position: Int; let paused: Bool }

    private func sessions() throws -> [Session] { try allSessions().filter { !earlier.contains($0.id) } }

    private func allSessions() throws -> [Session] {
        let answer = try JSONSerialization.jsonObject(with: ask("sessions")) as? [String: Any]
        return (answer?["activePlaybackSessions"] as? [[String: Any]] ?? []).compactMap { $0["session"] as? [String: Any] }.map {
            Session(id: $0["id"] as? String ?? "", ref: $0["playableRef"] as? String ?? "", method: $0["selectedMethod"] as? String ?? "",
                    position: $0["positionMs"] as? Int ?? 0, paused: $0["isPaused"] as? Bool ?? false)
        }
    }

    private func session(where matches: (Session) -> Bool, timeout: TimeInterval = 30) throws -> Session {
        let deadline = Date().addingTimeInterval(timeout)
        var seen: [Session] = []
        while Date() < deadline {
            seen = try sessions()
            if let found = seen.first(where: matches) { return found }
            usleep(300_000)
        }
        throw Unseen(description: "The server never saw it. It saw \(seen)")
    }

    private func stopped(_ ref: String) throws {
        let deadline = Date().addingTimeInterval(10)
        while Date() < deadline { if try !sessions().contains(where: { $0.ref == ref }) { return }; usleep(300_000) }
        XCTFail("still playing, as far as the server knows")
    }

    @discardableResult
    private func ask(_ path: String, post: Bool = false) throws -> Data {
        var request = URLRequest(url: URL(string: "http://127.0.0.1:7200/\(path)")!)
        if post { request.httpMethod = "POST" }
        var result: Result<Data, Error> = .failure(URLError(.timedOut))
        let done = DispatchSemaphore(value: 0)
        URLSession.shared.dataTask(with: request) { data, response, error in
            result = (response as? HTTPURLResponse)?.statusCode == 200 ? .success(data ?? Data()) : .failure(error ?? URLError(.badServerResponse))
            done.signal()
        }.resume()
        _ = done.wait(timeout: .now() + 20)
        return try result.get()
    }

    private func wait(_ what: String, timeout: TimeInterval = 10, for condition: () -> Bool) {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline { if condition() { return }; usleep(200_000) }
        XCTFail("waited for \(what)")
    }

    private func screenshot(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
        guard let folder = ProcessInfo.processInfo.environment["VOLT_SCREENSHOTS"] else { return }
        let test = self.name.components(separatedBy: " ").last?.trimmingCharacters(in: CharacterSet(charactersIn: "]")) ?? ""
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(test)-\(name).png"))
    }
}
