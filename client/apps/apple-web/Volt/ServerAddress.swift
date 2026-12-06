import Foundation

struct ServerAddress: Equatable {
    let origin: URL
    let player: URL

    init?(_ input: String) {
        let value = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty,
              let parts = URLComponents(string: value.contains("://") ? value : "http://\(value)"),
              let scheme = parts.scheme?.lowercased(), scheme == "https" || scheme == "http",
              let host = parts.host?.lowercased(), !host.isEmpty,
              parts.user == nil, parts.password == nil,
              parts.port.map({ (1...65535).contains($0) }) ?? true,
              ["", "/", "/player", "/player/"].contains(parts.path),
              parts.query == nil, parts.fragment == nil else { return nil }

        var normalized = URLComponents()
        normalized.scheme = scheme
        normalized.host = host
        if parts.port != Self.defaultPort(for: scheme) {
            normalized.port = parts.port
        }
        guard let origin = normalized.url else { return nil }
        normalized.path = "/player/"
        guard let player = normalized.url else { return nil }
        self.origin = origin
        self.player = player
    }

    func contains(_ url: URL) -> Bool {
        guard let candidate = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let server = URLComponents(url: origin, resolvingAgainstBaseURL: false),
              let scheme = server.scheme,
              candidate.scheme?.lowercased() == scheme,
              candidate.host?.lowercased() == server.host else { return false }
        let defaultPort = Self.defaultPort(for: scheme)
        return (candidate.port ?? defaultPort) == (server.port ?? defaultPort)
    }

    private static func defaultPort(for scheme: String) -> Int {
        scheme == "https" ? 443 : 80
    }
}
