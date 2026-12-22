import OSLog
import UserNotifications
import WebKit
#if os(iOS)
import BackgroundTasks
#endif

/// One alert as the server describes it.
struct ServerAlert: Decodable, Equatable {
    let id: String
    let group: String
    let title: String
    let body: String
    let link: String
}

/// Alerts for new episodes, recordings and server problems; see
/// web/src/notifications/device-alerts.ts. The page turns them on with a key that can only
/// collect alerts. The app then asks the server for news from time to time, so no push
/// service has to know about the server. On iPhone and iPad the system decides when a
/// closed app may ask.
@MainActor
final class Alerts: NSObject {
    static let shared = Alerts()
    nonisolated static let handlerName = "voltAlerts"
    nonisolated static let backgroundTask = "app.volt.media.alerts"
    private static let interval: TimeInterval = 15 * 60
    /// The wait after the server could not be asked. It doubles each time, up to `interval`.
    private static let firstRetry: TimeInterval = 5
    private static let log = Logger(subsystem: "app.volt.media", category: "alerts")

    private enum Key {
        static let server = "voltAlertsServer", key = "voltAlertsKey", shown = "voltAlertsShown"
    }

    var isServerPage: (URL) -> Bool = { _ in false }
    /// Opens a page of the player or the admin site after its alert was pressed.
    var open: (String) -> Void = { _ in }
    weak var webView: WKWebView?
    private let defaults: UserDefaults
    private let session: URLSession
    private var loop: Task<Void, Never>?

    init(defaults: UserDefaults = .standard, session: URLSession = URLSession(configuration: .ephemeral)) {
        self.defaults = defaults
        self.session = session
    }

    private var key: String? { defaults.string(forKey: Key.key) }

    /// Called once at launch, early enough to learn which alert opened the app.
    func start() {
        UNUserNotificationCenter.current().delegate = self
        startChecking()
    }

    /// Alerts belong to one server and end when the app moves to another.
    func serverOpened() {
        guard let server = defaults.string(forKey: Key.server), let url = URL(string: server), !isServerPage(url) else { return }
        disable()
    }

    // MARK: The page

    /// `window.VoltAlerts` for the page. The app corrects the state as soon as the page is there.
    static let bridgeScript = """
    (() => {
      let state = "off";
      const send = (...message) => window.webkit.messageHandlers.\(handlerName).postMessage(message);
      window.__voltAlertsState = value => { state = value; };
      window.VoltAlerts = Object.freeze({
        state: () => state,
        enable: (server, key) => send("enable", server, key),
        disable: () => { state = "off"; send("disable"); },
      });
      send("ready");
    })();
    """

    func receive(_ message: [String]) {
        switch message.first {
        case "ready":
            Task { await report(changed: false) }
        case "enable":
            guard message.count == 3, !message[2].isEmpty, let url = URL(string: message[1]), isServerPage(url) else { return }
            Task { await enable(server: message[1], key: message[2]) }
        case "disable":
            disable()
        default:
            break
        }
    }

    private func enable(server: String, key: String) async {
        let allowed = (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])) ?? false
        if allowed {
            defaults.removeObject(forKey: Key.shown)
            defaults.set(server, forKey: Key.server)
            defaults.set(key, forKey: Key.key)
            startChecking()
        } else {
            disable()
        }
        await report(changed: true)
    }

    private func disable() {
        loop?.cancel()
        loop = nil
        for name in [Key.server, Key.key, Key.shown] { defaults.removeObject(forKey: name) }
        #if os(iOS)
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: Self.backgroundTask)
        #endif
    }

    private func report(changed: Bool) async {
        let status = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
        let state = status == .denied ? "blocked" : key != nil && status != .notDetermined ? "on" : "off"
        let tell = changed ? "window.__voltAlertsChanged?.('\(state)');" : ""
        webView?.evaluateJavaScript("window.__voltAlertsState?.('\(state)');\(tell)", completionHandler: nil)
    }

    // MARK: Asking the server

    /// For as long as the app runs, as it does on a Mac or during background playback.
    private func startChecking() {
        loop?.cancel()
        guard key != nil else { return }
        loop = Task { [weak self] in
            var retry = Self.firstRetry
            while !Task.isCancelled {
                let answered = await self?.check() ?? true
                let wait = answered ? Self.interval : retry
                retry = answered ? Self.firstRetry : min(retry * 2, Self.interval)
                try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
            }
        }
    }

    #if os(iOS)
    /// Asks the system to wake the app when it is closed.
    func scheduleBackgroundCheck() {
        guard key != nil else { return }
        let request = BGAppRefreshTaskRequest(identifier: Self.backgroundTask)
        request.earliestBeginDate = Date(timeIntervalSinceNow: Self.interval)
        // Refused when someone has turned Background App Refresh off.
        try? BGTaskScheduler.shared.submit(request)
    }
    #endif

    /// False when the server could not be asked.
    @discardableResult
    func check() async -> Bool {
        guard let alerts = await collect() else { return false }
        for alert in alerts {
            let content = UNMutableNotificationContent()
            content.title = alert.title
            content.body = alert.body
            content.sound = .default
            content.userInfo = ["link": alert.link]
            // A newer alert about the same thing takes the place of the old one.
            try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: alert.group, content: content, trigger: nil))
        }
        return true
    }

    private struct Question: Encodable { let token: String; let shown: [String] }
    private struct Answer: Decodable { let notifications: [ServerAlert] }

    /// The alerts that were not shown yet, or nil when the server could not be asked.
    func collect() async -> [ServerAlert]? {
        guard let key, let server = defaults.string(forKey: Key.server),
              let url = URL(string: "/api/volt/notifications/feed", relativeTo: URL(string: server)) else { return [] }
        let shown = defaults.stringArray(forKey: Key.shown) ?? []
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 15)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONEncoder().encode(Question(token: key, shown: shown))
        let data: Data, response: URLResponse
        do {
            (data, response) = try await session.data(for: request, delegate: NoRedirects())
        } catch {
            Self.log.error("The server could not be asked for alerts: \((error as NSError).domain, privacy: .public) \((error as NSError).code)")
            return nil
        }
        // Alerts may have been turned off, or on for someone else, in the meantime.
        guard self.key == key else { return [] }
        let status = (response as? HTTPURLResponse)?.statusCode
        if status == 401 {
            // Signed out, or turned off elsewhere.
            disable()
            return []
        }
        guard status == 200, let alerts = try? JSONDecoder().decode(Answer.self, from: data).notifications else {
            Self.log.error("The server did not list its alerts: status \(status ?? 0)")
            return nil
        }
        // The server forgets what it was told was shown, so only this answer's alerts are kept.
        defaults.set(alerts.map(\.id), forKey: Key.shown)
        return alerts.filter { !shown.contains($0.id) }
    }

    /// Only pages of the server itself are opened.
    nonisolated static func checkedLink(_ link: Any?) -> String? {
        guard let link = link as? String, link.hasPrefix("/player/") || link.hasPrefix("/admin/"),
              !link.contains("\\"), !link.contains("..") else { return nil }
        return link
    }

    /// The key goes to the chosen server only.
    private final class NoRedirects: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
            completionHandler(nil)
        }
    }

    /// Keeps the web view from holding on to the alerts, and other pages from using them.
    final class MessageRelay: NSObject, WKScriptMessageHandler {
        func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
            MainActor.assumeIsolated {
                guard message.frameInfo.isMainFrame, let page = message.frameInfo.request.url ?? message.webView?.url,
                      message.webView === Alerts.shared.webView, Alerts.shared.isServerPage(page),
                      let values = message.body as? [String] else { return }
                Alerts.shared.receive(values)
            }
        }
    }
}

extension Alerts: UNUserNotificationCenterDelegate {
    /// Alerts also appear while the app is open.
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                            withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        completionHandler([.banner, .list, .sound])
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                            withCompletionHandler completionHandler: @escaping () -> Void) {
        let link = Self.checkedLink(response.notification.request.content.userInfo["link"])
        Task { @MainActor in
            if let link { Alerts.shared.open(link) }
        }
        completionHandler()
    }
}
