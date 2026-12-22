import Observation
import SwiftUI
import UIKit

/// Which server this Apple TV uses, who is signed in, and what the app should show for it.
@MainActor
@Observable
final class AppModel {
    enum Stage: Equatable {
        case opening
        case connect
        case approval(Authorization)
        case ownerSetup
        case accounts
        case signIn
        case unavailable(String)
        case ready(userId: String)
    }

    private(set) var stage = Stage.opening
    private(set) var saved = SavedState.load()
    private(set) var client: VoltClient?
    private(set) var preferences = PlayerPreferences()
    /// Goes up when something was watched or marked, so screens behind the player catch up.
    private(set) var revision = 0

    var quality: Quality {
        didSet { UserDefaults.standard.set(quality.rawValue, forKey: "quality") }
    }

    private var approval: Task<Void, Never>?
    /// People who just signed out here. A late answer from the server must not bring them back.
    private var signedOut: Set<String> = []

    init() {
        quality = UserDefaults.standard.string(forKey: "quality").flatMap(Quality.init) ?? .auto
        #if DEBUG
        // The automated tests start from an empty app, and name their server.
        if UserDefaults.standard.bool(forKey: "voltReset") { saved = SavedState() }
        if let address = UserDefaults.standard.string(forKey: "voltServerAddress"), let server = ServerAddress(address),
           saved.origin != server.origin { saved = SavedState(origin: server.origin, deviceId: saved.deviceId) }
        #endif
        saved.store()
    }

    var device: DeviceRegistration {
        DeviceRegistration(clientDeviceId: saved.deviceId, name: UIDevice.current.name, platform: "tvos")
    }
    var account: Account? { saved.accounts.first { $0.userId == saved.activeUserId } }
    var serverName: String { saved.serverName ?? saved.origin?.host ?? "VOLT" }

    // MARK: Connecting

    func open() async {
        guard let origin = saved.origin else { return show(.connect) }
        await enter(makeClient(origin, account: account))
    }

    /// Tries what someone typed. Returns why it didn't work.
    func connect(to input: String) async -> String? {
        let candidates = Self.candidates(input)
        guard !candidates.isEmpty else {
            return "Enter your server’s address, such as 192.168.1.20. Servers outside your home network need https://."
        }
        var problem = VoltError.offline
        for server in candidates {
            do { _ = try await VoltClient(origin: server.origin, device: device).handshake() } catch {
                if error as? VoltError == .notVolt { problem = .notVolt }
                continue
            }
            if saved.origin != server.origin { saved = SavedState(origin: server.origin, deviceId: saved.deviceId) }
            saved.store()
            await open()
            return nil
        }
        return problem.localizedDescription
    }

    /// People rarely know about ports, so a home address without one is tried on VOLT's own first.
    static func candidates(_ input: String) -> [ServerAddress] {
        guard let plain = ServerAddress(input) else { return [] }
        guard !input.contains("://"), plain.origin.scheme == "http", plain.origin.port == nil,
              var parts = URLComponents(url: plain.origin, resolvingAgainstBaseURL: false) else { return [plain] }
        parts.port = 7070
        return [parts.string.flatMap(ServerAddress.init), plain].compactMap { $0 }
    }

    func changeServer() {
        approval?.cancel()
        show(.connect)
    }

    private func makeClient(_ origin: URL, account: Account?) -> VoltClient {
        VoltClient(origin: origin, device: device, clientToken: saved.clientToken, account: account) { [weak self] account in
            Task { @MainActor in self?.renewed(account, from: origin) }
        }
    }

    private func enter(_ next: VoltClient, newIdentity: Bool = false) async {
        approval?.cancel()
        client = next
        show(.opening)
        do {
            let handshake = try await next.handshake()
            if let name = handshake.serverName, name != saved.serverName { saved.serverName = name; saved.store() }
            guard handshake.clientAuthorization == "approved" else {
                return await askForApproval(next, ownerMissing: handshake.ownerSetupRequired == true, newIdentity: newIdentity)
            }
            if handshake.ownerSetupRequired == true { return show(.ownerSetup) }
            guard let account else { return showAccounts() }
            try await next.resume()
            await finishSignIn(account)
        } catch {
            handle(error)
        }
    }

    private func askForApproval(_ client: VoltClient, ownerMissing: Bool, newIdentity: Bool) async {
        do {
            let request: Authorization
            do { request = try await client.requestAuthorization() } catch VoltError.notApproved where !newIdentity {
                // The server knows this Apple TV but not its token. Only a new request can prove who it is.
                saved.deviceId = UUID().uuidString
                saved.clientToken = nil
                saved.store()
                return await enter(makeClient(client.origin, account: account), newIdentity: true)
            }
            if let token = await client.clientToken { saved.clientToken = token; saved.store() }
            if request.state == "APPROVED" {
                if ownerMissing { return show(.ownerSetup) }
                return await enter(makeClient(client.origin, account: account), newIdentity: true)
            }
            show(.approval(request))
            if request.state == "PENDING" { waitForApproval(client) }
        } catch VoltError.notApproved {
            show(.unavailable("The server didn’t accept this Apple TV. Ask its owner to remove it under Server settings → Devices, then try again."))
        } catch { handle(error) }
    }

    private func waitForApproval(_ client: VoltClient) {
        approval = Task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(3))
                guard !Task.isCancelled, let status = try? await client.authorizationStatus(), status.state != "PENDING" else { continue }
                guard !Task.isCancelled else { return }
                approval = nil
                if status.state == "APPROVED" { await enter(client) } else { show(.approval(status)) }
                return
            }
        }
    }

    func tryAgain() async {
        guard let client else { return await open() }
        await enter(client)
    }

    // MARK: Signing in

    func finishSignIn(_ account: Account) async {
        // The client has already handed over the newest token, so keep that one.
        let latest = await client?.account ?? account
        signedOut.remove(latest.userId)
        remember(latest)
        saved.activeUserId = latest.userId
        saved.store()
        preferences = (try? await client?.loadPreferences()) ?? PlayerPreferences()
        show(.ready(userId: latest.userId))
    }

    /// Returns what went wrong, or nil when the account opened.
    func switchTo(_ account: Account, pin: String? = nil) async -> VoltError? {
        guard let origin = saved.origin else { return .offline }
        let next = makeClient(origin, account: account)
        do { try await next.resume(pin: pin) } catch let error as VoltError {
            if error == .signedOut { forget(account.userId) }
            return error
        } catch { return .offline }
        client = next
        await finishSignIn(account)
        return nil
    }

    func addAccount() {
        guard let origin = saved.origin else { return show(.connect) }
        client = makeClient(origin, account: nil)
        show(.signIn)
    }

    func showAccounts() { if saved.accounts.isEmpty { addAccount() } else { show(.accounts) } }

    func signOut() async {
        guard let account else { return }
        let old = client
        signedOut.insert(account.userId)
        forget(account.userId)
        showAccounts()
        await old?.signOut()
    }

    private func renewed(_ account: Account, from origin: URL) {
        guard saved.origin == origin, !signedOut.contains(account.userId) else { return }
        remember(account)
    }

    private func remember(_ account: Account) {
        if let index = saved.accounts.firstIndex(where: { $0.userId == account.userId }) { saved.accounts[index] = account }
        else { saved.accounts.append(account) }
        saved.store()
    }

    private func forget(_ userId: String) {
        saved.accounts.removeAll { $0.userId == userId }
        if saved.activeUserId == userId { saved.activeUserId = nil }
        saved.store()
    }

    // MARK: While in use

    /// Deals with failures that end the visit. Returns words for the ones a screen should show itself.
    @discardableResult
    func report(_ error: Error) -> String? {
        if error is CancellationError { return nil }
        switch error as? VoltError {
        case .signedOut?, .notApproved?: handle(error); return nil
        default: return error.localizedDescription
        }
    }

    private func handle(_ error: Error) {
        if error is CancellationError { return }
        switch error as? VoltError {
        case .signedOut?:
            if let userId = saved.activeUserId { forget(userId) }
            showAccounts()
        case .notApproved?:
            guard let client else { return show(.connect) }
            show(.opening)
            Task { await askForApproval(client, ownerMissing: false, newIdentity: false) }
        case let failure? where failure.code == "PIN_REQUIRED": show(.accounts)
        default: show(.unavailable(error.localizedDescription))
        }
    }

    func changed() { revision += 1 }

    func update(_ change: [String: String]) {
        preferences.apply(change)
        let client = client
        Task { try? await client?.savePreferences(change) }
    }

    private func show(_ next: Stage) { stage = next }
}
