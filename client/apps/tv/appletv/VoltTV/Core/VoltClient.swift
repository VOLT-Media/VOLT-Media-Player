import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// Why a request failed, in words for the person in front of the TV.
enum VoltError: Error, Equatable {
    /// The server could not be reached.
    case offline
    case notVolt
    /// The owner has not approved this Apple TV, or took the approval back.
    case notApproved
    /// The saved sign-in is no longer good. Sign in again.
    case signedOut
    case server(message: String, code: String?)

    /// What an administrator says when they end someone's stream. Trying again by itself would defy them.
    var administratorStop: String? {
        guard case .server(let message, _) = self, let start = message.range(of: "Stopped by the server administrator") else { return nil }
        let note = message[start.upperBound...].drop { ": .".contains($0) }.trimmingCharacters(in: .whitespacesAndNewlines)
        return note.isEmpty ? "The person who runs this server stopped it." : "The person who runs this server stopped it and said: “\(note)”"
    }

    var code: String? { if case .server(_, let code) = self { return code } else { return nil } }
}

extension VoltError: LocalizedError {
    var errorDescription: String? {
        switch self {
        case .offline: return "Your VOLT server can’t be reached. Check that it’s on and that this Apple TV is on the same network."
        case .notVolt: return "There’s no VOLT server at that address."
        case .notApproved: return "This Apple TV isn’t approved on the server yet."
        case .signedOut: return "You’ve been signed out. Sign in again."
        case .server(let message, let code):
            switch code {
            case "PASSWORD_CHANGE_REQUIRED": return "Choose a new password on a phone or computer first, then sign in here."
            case "TWO_FACTOR_INVALID": return "That two-step code isn’t right. Try the newest one."
            default: break
            }
            if let administratorStop { return administratorStop }
            if message.lowercased().contains("invalid username or password") {
                return "That username and password don’t match. Check both and try again."
            }
            return message.isEmpty ? "Something went wrong on the server." : message
        }
    }
}

struct DeviceRegistration: Codable, Equatable {
    let clientDeviceId: String
    let name: String
    let platform: String
}

struct Handshake: Decodable {
    let product: String
    let clientAuthorization: String
    let ownerSetupRequired: Bool?
    let serverName: String?
}

struct Authorization: Decodable, Equatable {
    let state: String
    let pairingCode: String?
    let clientToken: String?
    let pollAfterSeconds: Int?
}

struct Account: Codable, Equatable, Identifiable {
    let userId: String
    let username: String
    let displayName: String
    var refreshToken: String
    var id: String { userId }
}

struct QuickConnect: Decodable, Equatable {
    let secret: String
    let code: String
    let authenticated: Bool
    private enum CodingKeys: String, CodingKey { case secret = "Secret", code = "Code", authenticated = "Authenticated" }
    var spacedCode: String { code.count == 6 ? "\(code.prefix(3)) \(code.suffix(3))" : code }
}

struct SignedIn: Decodable {
    struct Viewer: Decodable { let id: String; let username: String; let displayName: String }
    let viewer: Viewer
    let accessToken: String
    let refreshToken: String
    let accessTokenExpiresAtMs: String

    var account: Account {
        Account(userId: viewer.id, username: viewer.username, displayName: viewer.displayName, refreshToken: refreshToken)
    }
}

/// Talks to one VOLT server as one Apple TV and, once signed in, one person.
actor VoltClient {
    nonisolated let origin: URL
    nonisolated let device: DeviceRegistration
    private(set) var clientToken: String?
    private(set) var account: Account?

    private let session: URLSession
    /// Refresh tokens work once, so a new one has to be stored before anything else happens.
    private let accountChanged: @Sendable (Account) -> Void
    private var accessToken: String?
    private var expiresAt = Date.distantPast
    private var refreshing: Task<String, Error>?

    init(origin: URL, device: DeviceRegistration, clientToken: String? = nil, account: Account? = nil,
         accountChanged: @escaping @Sendable (Account) -> Void = { _ in }) {
        self.origin = origin
        self.device = device
        self.clientToken = clientToken
        self.account = account
        self.accountChanged = accountChanged
        let configuration = URLSessionConfiguration.default
        // The app carries its own tokens. A cookie from the server must not speak for someone else.
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.timeoutIntervalForRequest = 30
        session = URLSession(configuration: configuration, delegate: RedirectRule(), delegateQueue: nil)
    }

    /// A redirect takes the request's tokens along, so it may only lead back to the same server.
    /// Artwork from elsewhere carries none, and may move as long as it stays encrypted.
    private final class RedirectRule: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
            guard let from = task.originalRequest?.url, let to = request.url else { return completionHandler(nil) }
            let carriesTokens = ["X-Volt-Client", "Authorization"].contains { task.originalRequest?.value(forHTTPHeaderField: $0) != nil }
            completionHandler(VoltClient.sameOrigin(from, to) || (!carriesTokens && to.scheme == "https") ? request : nil)
        }
    }

    // MARK: Connecting

    func handshake() async throws -> Handshake {
        var parts = URLComponents(url: url("/api/volt/handshake"), resolvingAgainstBaseURL: false)!
        parts.queryItems = [URLQueryItem(name: "clientDeviceId", value: device.clientDeviceId)]
        var request = URLRequest(url: parts.url!)
        request.timeoutInterval = 10
        let (data, response) = try await send(request)
        guard response.statusCode == 200, let handshake = try? JSONDecoder().decode(Handshake.self, from: data),
              handshake.product == "volt" else { throw VoltError.notVolt }
        return handshake
    }

    /// Asks the owner to let this Apple TV in. On an unclaimed server it is let in at once.
    func requestAuthorization() async throws -> Authorization {
        let result: Authorization = try await field("requestClientAuthorization", Queries.requestAuthorization,
                                                    ["input": .device(device)], signedIn: false)
        if let token = result.clientToken { clientToken = token }
        return result
    }

    func authorizationStatus() async throws -> Authorization {
        try await field("clientAuthorizationStatus", Queries.authorizationStatus,
                        ["clientDeviceId": .string(device.clientDeviceId)], signedIn: false)
    }

    // MARK: Signing in

    func signIn(username: String, password: String, pin: String? = nil, twoFactorCode: String? = nil) async throws -> Account {
        try await signIn(field: "signIn", Queries.signIn, ["input": .object([
            "username": .string(username), "password": .string(password), "device": .device(device),
            "pin": .optional(pin), "twoFactorCode": .optional(twoFactorCode),
        ])])
    }

    /// A code to approve on a phone, so nobody types a password with a remote.
    func startQuickConnect() async throws -> QuickConnect {
        func clean(_ text: String) -> String { text.replacingOccurrences(of: "\"", with: "'") }
        var request = URLRequest(url: url("/QuickConnect/Initiate"))
        request.httpMethod = "POST"
        // Header values are ASCII. A TV called "Télé" still needs to get through.
        let name = clean(device.name).addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed.union(.whitespaces)) ?? "Apple TV"
        request.setValue("MediaBrowser Client=\"Volt Apple TV\", Device=\"\(name)\", DeviceId=\"\(clean(device.clientDeviceId))\", Version=\"1\"",
                         forHTTPHeaderField: "Authorization")
        let (data, response) = try await send(request)
        guard response.statusCode == 200, let result = try? JSONDecoder().decode(QuickConnect.self, from: data) else {
            throw VoltError.server(message: "This server could not create a sign-in code.", code: nil)
        }
        return result
    }

    /// Nil once the code has expired.
    func quickConnectStatus(_ secret: String) async throws -> QuickConnect? {
        var parts = URLComponents(url: url("/QuickConnect/Connect"), resolvingAgainstBaseURL: false)!
        parts.queryItems = [URLQueryItem(name: "secret", value: secret)]
        let (data, response) = try await send(URLRequest(url: parts.url!))
        if response.statusCode == 404 { return nil }
        guard response.statusCode == 200 else { throw VoltError.offline }
        return try JSONDecoder().decode(QuickConnect.self, from: data)
    }

    func signIn(quickConnect secret: String) async throws -> Account {
        try await signIn(field: "signInWithQuickConnect", Queries.signInWithQuickConnect,
                         ["secret": .string(secret), "device": .device(device)])
    }

    /// Opens a saved account again. Throws a PIN_REQUIRED error when its owner locked it with a PIN.
    func resume(pin: String? = nil) async throws {
        _ = try await refresh(pin: pin)
    }

    func signOut() async {
        _ = try? await graphql(Queries.signOut, [:], signedIn: true, as: [String: Bool].self)
        accessToken = nil
        account = nil
    }

    private func signIn(field name: String, _ query: String, _ variables: [String: JSONValue]) async throws -> Account {
        let result: SignedIn = try await field(name, query, variables, signedIn: false)
        adopt(result)
        return result.account
    }

    private func adopt(_ result: SignedIn) {
        account = result.account
        accountChanged(result.account)
        accessToken = result.accessToken
        // Renew a little early, so a request never leaves with a token about to lapse.
        expiresAt = Date(timeIntervalSince1970: (Double(result.accessTokenExpiresAtMs) ?? 0) / 1000 - 30)
    }

    private func currentAccessToken() async throws -> String {
        if let accessToken, expiresAt > Date() { return accessToken }
        return try await refresh(pin: nil)
    }

    /// Requests made at the same time share one refresh: the second use of a token would sign the TV out.
    private func refresh(pin: String?) async throws -> String {
        if let refreshing { return try await refreshing.value }
        guard let account else { throw VoltError.signedOut }
        let task = Task { () throws -> String in
            let result: SignedIn
            do {
                result = try await field("refreshSession", Queries.refreshSession,
                                         ["input": .object(["refreshToken": .string(account.refreshToken), "pin": .optional(pin)])],
                                         signedIn: false)
            } catch let error as VoltError {
                // A server in trouble, or one that wants a PIN, has not ended the sign-in.
                throw error.code == "UNAUTHENTICATED" ? VoltError.signedOut : error
            }
            adopt(result)
            return result.accessToken
        }
        refreshing = task
        defer { refreshing = nil }
        return try await task.value
    }

    // MARK: Requests

    func field<T: Decodable>(_ name: String, _ query: String, _ variables: [String: JSONValue] = [:],
                             signedIn: Bool = true) async throws -> T {
        let data = try await graphql(query, variables, signedIn: signedIn, as: [String: T].self)
        guard let value = data[name] else { throw VoltError.server(message: "", code: nil) }
        return value
    }

    /// For fields the server may leave empty, such as a title that was removed.
    func optionalField<T: Decodable>(_ name: String, _ query: String, _ variables: [String: JSONValue] = [:]) async throws -> T? {
        try await graphql(query, variables, signedIn: true, as: [String: T?].self)[name] ?? nil
    }

    func graphql<T: Decodable>(_ query: String, _ variables: [String: JSONValue], signedIn: Bool, as type: T.Type) async throws -> T {
        do {
            return try await attempt(query, variables, token: signedIn ? currentAccessToken() : nil)
        } catch VoltError.signedOut where signedIn && accessToken != nil {
            // The server ended the token early, for example after it restarted. Try a fresh one, once.
            accessToken = nil
            return try await attempt(query, variables, token: currentAccessToken())
        }
    }

    private struct Envelope<T: Decodable>: Decodable {
        struct Failure: Decodable {
            struct Extensions: Decodable { let code: String? }
            let message: String
            let extensions: Extensions?
        }
        let data: T?
        let errors: [Failure]?

        init(from decoder: Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            errors = try values.decodeIfPresent([Failure].self, forKey: .errors)
            // A failed request leaves its field empty, which would not decode as T.
            data = errors?.isEmpty == false ? nil : try values.decodeIfPresent(T.self, forKey: .data)
        }
        private enum CodingKeys: String, CodingKey { case data, errors }
    }

    private func attempt<T: Decodable>(_ query: String, _ variables: [String: JSONValue], token: String?) async throws -> T {
        var request = URLRequest(url: url("/graphql"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        request.httpBody = try JSONEncoder().encode(["query": JSONValue.string(query), "variables": .object(variables)])
        let (data, response) = try await send(request)
        let envelope: Envelope<T>
        do {
            envelope = try JSONDecoder().decode(Envelope<T>.self, from: data)
        } catch {
            if response.statusCode == 401 { throw VoltError.signedOut }
            if response.statusCode == 200 { throw VoltError.server(message: "This server sent an answer the app doesn’t understand. Update both.", code: "DECODE") }
            throw VoltError.server(message: "The server had a problem (\(response.statusCode)). Try again.", code: "HTTP")
        }
        if let failure = envelope.errors?.first {
            switch failure.extensions?.code {
            case "CLIENT_NOT_AUTHORIZED": throw VoltError.notApproved
            // Without a token this is about what was typed, such as a wrong password.
            case "UNAUTHENTICATED" where token != nil: throw VoltError.signedOut
            case let code: throw VoltError.server(message: failure.message, code: code)
            }
        }
        if response.statusCode == 401 { throw VoltError.signedOut }
        guard let result = envelope.data else { throw VoltError.server(message: "", code: nil) }
        return result
    }

    /// Artwork, subtitles and other files that only this approved Apple TV may fetch.
    func file(_ path: String) async throws -> (Data, HTTPURLResponse) {
        guard let target = resolve(path) else { throw VoltError.server(message: "", code: nil) }
        // Nothing personal goes to anyone but the server itself.
        guard isOwn(target) else {
            guard target.scheme == "https" else { throw VoltError.server(message: "", code: nil) }
            return try await perform(URLRequest(url: target))
        }
        var request = URLRequest(url: target)
        if let token = try? await currentAccessToken() { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        return try await send(request)
    }

    private func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        var request = request
        if let clientToken { request.setValue(clientToken, forHTTPHeaderField: "X-Volt-Client") }
        return try await perform(request)
    }

    private func perform(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        do {
            let (data, response) = try await session.data(for: request)
            guard let response = response as? HTTPURLResponse else { throw VoltError.offline }
            return (data, response)
        } catch let error as VoltError {
            throw error
        } catch {
            if Task.isCancelled || (error as? URLError)?.code == .cancelled { throw CancellationError() }
            throw VoltError.offline
        }
    }

    // MARK: Addresses

    private nonisolated func url(_ path: String) -> URL { URL(string: path, relativeTo: origin)!.absoluteURL }

    nonisolated func resolve(_ path: String) -> URL? { URL(string: path, relativeTo: origin)?.absoluteURL }

    nonisolated func isOwn(_ url: URL) -> Bool { Self.sameOrigin(url, origin) }

    static func sameOrigin(_ one: URL, _ other: URL) -> Bool {
        func port(_ url: URL) -> Int { url.port ?? (url.scheme == "https" ? 443 : 80) }
        return one.scheme == other.scheme && one.host == other.host && port(one) == port(other)
    }

    /// AVPlayer fetches video itself. This cookie shows the server that it belongs to this Apple TV.
    func mediaCookies() -> [HTTPCookie] {
        guard let clientToken, let host = origin.host else { return [] }
        var properties: [HTTPCookiePropertyKey: Any] = [.name: "volt_client", .value: clientToken, .domain: host, .path: "/"]
        if origin.scheme == "https" { properties[.secure] = "TRUE" }
        return [HTTPCookie(properties: properties)].compactMap { $0 }
    }
}
