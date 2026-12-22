import Foundation
import Security

/// Kept in the Keychain: it holds what signs people in, and tvOS may clear an app's other files.
struct SavedState: Codable {
    var origin: URL?
    var serverName: String?
    var deviceId: String
    var clientToken: String?
    var accounts: [Account] = []
    var activeUserId: String?

    init(origin: URL? = nil, deviceId: String = UUID().uuidString) {
        self.origin = origin
        self.deviceId = deviceId
    }

    static func load() -> SavedState {
        Keychain.read().flatMap { try? JSONDecoder().decode(SavedState.self, from: $0) } ?? SavedState()
    }

    func store() {
        if let data = try? JSONEncoder().encode(self) { Keychain.write(data) }
    }
}

private enum Keychain {
    static let item: [CFString: Any] = [kSecClass: kSecClassGenericPassword, kSecAttrService: "app.volt.media.tv", kSecAttrAccount: "state"]

    static func read() -> Data? {
        var query = item
        query[kSecReturnData] = true
        var result: CFTypeRef?
        return SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess ? result as? Data : nil
    }

    static func write(_ data: Data) {
        // Never leaves this Apple TV, not even in a backup.
        let values: [CFString: Any] = [kSecValueData: data, kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        var status = SecItemUpdate(item as CFDictionary, values as CFDictionary)
        if status == errSecItemNotFound { status = SecItemAdd(item.merging(values) { $1 } as CFDictionary, nil) }
        if status != errSecSuccess { NSLog("VOLT could not save its sign-in: %d", Int(status)) }
    }
}
