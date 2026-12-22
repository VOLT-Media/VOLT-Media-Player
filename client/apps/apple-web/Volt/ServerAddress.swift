import Foundation

struct ServerAddress: Equatable {
    let origin: URL
    let player: URL

    init?(_ input: String) {
        let value = input.trimmingCharacters(in: .whitespacesAndNewlines)
        // A bare address means HTTP only on the home network; anything else is HTTPS.
        let withScheme = value.contains("://")
            ? value
            : (URLComponents(string: "http://\(value)")?.host.map(Self.isHomeNetworkHost) == true
                ? "http://\(value)" : "https://\(value)")
        guard !value.isEmpty,
              let parts = URLComponents(string: withScheme),
              let scheme = parts.scheme?.lowercased(), scheme == "https" || scheme == "http",
              let host = parts.host?.lowercased(), !host.isEmpty,
              // Passwords and session tokens must never cross the internet unencrypted.
              scheme == "https" || Self.isHomeNetworkHost(host),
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

    /// This device, a private, link-local or VPN-overlay IP address, or a home-network name
    /// (no dots, or `.local`, `.lan`, `.home.arpa`, `.internal`).
    static func isHomeNetworkHost(_ rawHost: String) -> Bool {
        let host = rawHost.lowercased()
            .trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
            .trimmingCharacters(in: CharacterSet(charactersIn: "."))
        if host == "localhost" || host.hasSuffix(".localhost") { return true }
        let octets = host.split(separator: ".", omittingEmptySubsequences: false).map { Int($0) }
        if octets.count == 4, octets.allSatisfy({ $0 != nil && (0...255).contains($0!) }) {
            let a = octets[0]!, b = octets[1]!
            return a == 127 || a == 10 || (a == 172 && (16...31).contains(b))
                || (a == 192 && b == 168) || (a == 169 && b == 254)
                || (a == 100 && (64...127).contains(b)) // VPN overlays such as Tailscale
        }
        if host.contains(":") {
            return host == "::1" || host.hasPrefix("fe80:") || host.hasPrefix("fc") || host.hasPrefix("fd")
        }
        if !host.contains(".") { return true }
        return [".local", ".lan", ".home.arpa", ".internal"].contains { host.hasSuffix($0) }
    }
}
