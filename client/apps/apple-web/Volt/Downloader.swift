#if os(iOS)
import Combine
import UIKit
import WebKit

/// Fetches the waiting titles through the system, which goes on while the app is closed.
@MainActor
final class Downloader: NSObject {
    static let shared = Downloader()
    static let sessionName = "app.volt.media.downloads"
    /// The server prepares videos one by one, so only the next few are asked for.
    private static let lookAhead = 3
    private static let spareBytes: Int64 = 200 << 20

    let downloads: Downloads
    /// The system wants to hear when everything that happened in the background is dealt with.
    var backgroundEventsHandled: (() -> Void)?

    private var session: URLSession!
    private var tasks: [String: URLSessionDownloadTask] = [:]
    private var starting = false
    private var startAgain = false
    private var polling: Task<Void, Never>?
    /// For starting more while the web view's cookies can't be read in the background.
    private var lastCookies: [URL: String] = [:]
    private var shownAt: [String: Date] = [:]

    private override init() {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        downloads = Downloads(folder: support.appendingPathComponent("Downloads", isDirectory: true))
        super.init()
        downloads.cancelled = { [weak self] item in self?.cancel(item) }
        let configuration = URLSessionConfiguration.background(withIdentifier: Self.sessionName)
        configuration.sessionSendsLaunchEvents = true
        configuration.isDiscretionary = false
        configuration.httpMaximumConnectionsPerHost = 1
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.urlCache = nil
        session = URLSession(configuration: configuration, delegate: self, delegateQueue: .main)
        session.getAllTasks { [weak self] running in
            Task { @MainActor in self?.adopt(running) }
        }
    }

    /// Downloads that went on without the app.
    private func adopt(_ running: [URLSessionTask]) {
        for task in running {
            guard let id = task.taskDescription, let item = downloads.item(id), item.isActive,
                  task.originalRequest?.url == item.url, let download = task as? URLSessionDownloadTask else {
                task.cancel()
                continue
            }
            if tasks[id] == nil { tasks[id] = download }
        }
        run()
    }

    // MARK: Queue

    /// Starts whatever is waiting. Safe to call at any time.
    func run() {
        guard !starting else { startAgain = true; return }
        starting = true
        Task {
            await startWaiting()
            starting = false
            if startAgain { startAgain = false; run() }
        }
        poll()
    }

    private func startWaiting() async {
        var preparing = 0
        for item in downloads.waiting {
            if item.needsPreparing {
                preparing += 1
                if preparing > Self.lookAhead { continue }
            }
            guard tasks[item.id] == nil else { continue }
            guard downloads.freeBytes > item.estimatedBytes + Self.spareBytes else {
                downloads.setState(item.id, .failed, "There isn’t enough space on this device.")
                continue
            }
            let cookies = await cookies(for: item)
            // It may have been paused or deleted while the cookies were read.
            guard tasks[item.id] == nil, let now = downloads.item(item.id), now.isActive, now.path == item.path else { continue }
            start(item, cookies: cookies)
        }
    }

    private func start(_ item: DownloadItem, cookies: String?, after seconds: TimeInterval = 0) {
        let task: URLSessionDownloadTask
        if let resume = try? Data(contentsOf: downloads.resumeData(item)) {
            task = session.downloadTask(withResumeData: resume)
        } else {
            var request = URLRequest(url: item.url)
            if let cookies { request.setValue(cookies, forHTTPHeaderField: "Cookie") }
            request.allowsCellularAccess = !downloads.wifiOnly
            request.allowsExpensiveNetworkAccess = !downloads.wifiOnly
            request.allowsConstrainedNetworkAccess = !downloads.wifiOnly
            task = session.downloadTask(with: request)
        }
        task.taskDescription = item.id
        if seconds > 0 { task.earliestBeginDate = Date().addingTimeInterval(seconds) }
        task.countOfBytesClientExpectsToReceive = max(1, item.estimatedBytes - item.bytes)
        tasks[item.id] = task
        task.resume()
    }

    private func cookies(for item: DownloadItem) async -> String? {
        let all = await WKWebsiteDataStore.default().httpCookieStore.allCookies().filter { NativeVideo.cookie($0, matches: item.url) }
        if !all.isEmpty { lastCookies[item.server] = all.map { "\($0.name)=\($0.value)" }.joined(separator: "; ") }
        return lastCookies[item.server]
    }

    func pause(_ id: String) {
        guard let item = downloads.item(id), item.isActive else { return }
        downloads.setState(id, .paused)
        let resume = downloads.resumeData(item)
        tasks.removeValue(forKey: id)?.cancel { data in try? data?.write(to: resume) }
    }

    /// Continues a paused title, or tries a failed one again.
    func resume(_ id: String) {
        guard let item = downloads.item(id), item.state == .paused || item.state == .failed else { return }
        downloads.setState(id, .queued)
        run()
    }

    func setWifiOnly(_ value: Bool) {
        downloads.setWifiOnly(value)
        // A running request keeps the networks it was made for.
        for (id, task) in tasks {
            guard let item = downloads.item(id) else { continue }
            tasks[id] = nil
            task.cancel()
            try? FileManager.default.removeItem(at: downloads.resumeData(item))
            downloads.change(id) { ($0.state, $0.bytes) = (.queued, 0) }
        }
        run()
    }

    private func cancel(_ item: DownloadItem) {
        tasks.removeValue(forKey: item.id)?.cancel()
        if item.state != .removed { release(item) }
    }

    /// Lets the server delete the copy it made. Without this it does so after a while.
    private func release(_ item: DownloadItem) {
        Task {
            var request = URLRequest(url: item.url.deletingLastPathComponent())
            request.httpMethod = "DELETE"
            request.setValue(await cookies(for: item), forHTTPHeaderField: "Cookie")
            request.httpShouldHandleCookies = false
            _ = try? await URLSession.shared.data(for: request)
        }
    }

    // MARK: Preparing

    /// While the app is open, asks how far the server is and starts as soon as it is ready.
    private func poll() {
        guard polling == nil else { return }
        polling = Task {
            while !Task.isCancelled, UIApplication.shared.applicationState != .background {
                let preparing = downloads.waiting.filter { $0.state == .preparing }.prefix(Self.lookAhead)
                if preparing.isEmpty { break }
                for item in preparing { await askStatus(item) }
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
            polling = nil
        }
    }

    private struct Status: Decodable {
        var state: String
        var percent: Int?
        var message: String?
    }

    private func askStatus(_ item: DownloadItem) async {
        var request = URLRequest(url: item.url.deletingLastPathComponent().appendingPathComponent("status"))
        request.setValue(await cookies(for: item), forHTTPHeaderField: "Cookie")
        request.httpShouldHandleCookies = false
        guard let (data, _) = try? await URLSession.shared.data(for: request),
              let status = try? JSONDecoder().decode(Status.self, from: data),
              let now = downloads.item(item.id), now.state == .preparing, now.path == item.path else { return }
        switch status.state {
        case "READY":
            // The waiting request would only try again later.
            tasks.removeValue(forKey: item.id)?.cancel()
            downloads.change(item.id) { ($0.state, $0.needsPreparing, $0.preparedPercent) = (.queued, false, nil) }
            run()
        case "FAILED":
            tasks.removeValue(forKey: item.id)?.cancel()
            downloads.setState(item.id, .failed, status.message ?? "The server couldn’t prepare this video.")
            run()
        default:
            if status.percent != now.preparedPercent { downloads.change(item.id) { $0.preparedPercent = status.percent } }
        }
    }

    // MARK: Results

    private func isCurrent(_ task: URLSessionTask) -> String? {
        guard let id = task.taskDescription, tasks[id] === task || tasks[id]?.taskIdentifier == task.taskIdentifier else { return nil }
        return id
    }

    private func received(_ task: URLSessionTask, bytes: Int64, of total: Int64) {
        guard let id = isCurrent(task), (task.response as? HTTPURLResponse).map({ $0.statusCode < 300 }) ?? true else { return }
        let first = downloads.item(id)?.state != .downloading
        if !first, let shown = shownAt[id], Date().timeIntervalSince(shown) < 1 { return }
        shownAt[id] = Date()
        downloads.change(id, saving: first) {
            ($0.state, $0.message, $0.preparedPercent) = (.downloading, nil, nil)
            $0.bytes = bytes
            if total > 0 { $0.totalBytes = total }
        }
    }

    private func finished(_ task: URLSessionTask, at temporary: URL) {
        guard let id = isCurrent(task), let item = downloads.item(id) else { return }
        tasks[id] = nil
        let response = task.response as? HTTPURLResponse
        switch response?.statusCode ?? 0 {
        case 200, 206:
            do {
                try downloads.finish(id, from: temporary)
                release(item)
            } catch {
                downloads.setState(id, .failed, "The video couldn’t be saved on this device.")
            }
        case 503:
            let status = (try? Data(contentsOf: temporary)).flatMap { try? JSONDecoder().decode(Status.self, from: $0) }
            downloads.change(id) { ($0.state, $0.message, $0.preparedPercent) = (.preparing, nil, status?.percent) }
            // The system wakes the app for this even when it is closed.
            start(item, cookies: task.originalRequest?.value(forHTTPHeaderField: "Cookie") ?? lastCookies[item.server], after: 60)
            poll()
            return
        case 422:
            let status = (try? Data(contentsOf: temporary)).flatMap { try? JSONDecoder().decode(Status.self, from: $0) }
            downloads.setState(id, .failed, status?.message ?? "The server couldn’t prepare this video.")
        case 401, 403, 404:
            downloads.setState(id, .expired, "Open Volt to continue")
        default:
            downloads.setState(id, .paused, "The server had a problem. Resume to try again.")
        }
        run()
    }

    private func failed(_ task: URLSessionTask, _ error: Error) {
        guard let id = isCurrent(task), let item = downloads.item(id) else { return }
        tasks[id] = nil
        let error = error as NSError
        let resume = error.userInfo[NSURLSessionDownloadTaskResumeData] as? Data
        try? FileManager.default.removeItem(at: downloads.resumeData(item))
        try? resume?.write(to: downloads.resumeData(item))
        NSLog("Volt: a download was interrupted: %@", error.localizedDescription)
        downloads.setState(id, .paused, "The server can’t be reached. Resume when it’s back.")
        run()
    }

    fileprivate func allEventsDelivered() {
        backgroundEventsHandled?()
        backgroundEventsHandled = nil
    }
}

/// Every call arrives on the main queue, as the session was told.
extension Downloader: URLSessionDownloadDelegate {
    nonisolated func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData written: Int64,
                                totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64) {
        MainActor.assumeIsolated { received(downloadTask, bytes: totalBytesWritten, of: totalBytesExpectedToWrite) }
    }

    nonisolated func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
        MainActor.assumeIsolated { finished(downloadTask, at: location) }
    }

    nonisolated func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard let error else { return }
        MainActor.assumeIsolated { failed(task, error) }
    }

    nonisolated func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        MainActor.assumeIsolated { allEventsDelivered() }
    }
}

/// iOS opens the app unseen when downloads finished or need attention.
final class AppDelegate: NSObject, UIApplicationDelegate {
    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?) -> Bool {
        _ = Downloader.shared
        return true
    }

    func application(_ application: UIApplication, handleEventsForBackgroundURLSession identifier: String,
                     completionHandler: @escaping () -> Void) {
        if identifier == Downloader.sessionName { Downloader.shared.backgroundEventsHandled = completionHandler } else { completionHandler() }
    }
}

/// What the page can do with the titles on this device. The other side is downloads.ts.
@MainActor
final class DownloadsBridge: NSObject, WKScriptMessageHandler {
    static let handlerName = "voltDownloads"
    static let script = """
    (() => {
      const post = (...message) => window.webkit.messageHandlers.\(handlerName).postMessage(message);
      const bridge = {};
      for (const name of ["setAccount", "start", "remove", "synced", "refresh", "open"]) bridge[name] = value => post(name, value ?? null);
      Object.defineProperty(window, "VoltDownloads", { value: Object.freeze(bridge) });
    })();
    """

    var server: () -> ServerAddress? = { nil }
    var open: () -> Void = {}
    private weak var webView: WKWebView?
    private var changes: AnyCancellable?

    override init() {
        super.init()
        changes = Downloader.shared.downloads.objectWillChange
            .throttle(for: .milliseconds(500), scheduler: DispatchQueue.main, latest: true)
            .sink { [weak self] _ in MainActor.assumeIsolated { self?.push() } }
    }

    /// Before the first page loads. The content controller belongs to this web view and keeps the bridge.
    func attach(to webView: WKWebView) {
        self.webView = webView
        let content = webView.configuration.userContentController
        content.add(self, name: Self.handlerName)
        content.addUserScript(WKUserScript(source: Self.script, injectionTime: .atDocumentStart, forMainFrameOnly: true))
    }

    private func push() {
        guard let page = webView?.url, server()?.contains(page) == true,
              let data = try? JSONSerialization.data(withJSONObject: Downloader.shared.downloads.pageState) else { return }
        webView?.evaluateJavaScript("window.__voltDownloads&&window.__voltDownloads(\(String(decoding: data, as: UTF8.self)))", completionHandler: nil)
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, let server = server(),
              let page = message.frameInfo.request.url ?? message.webView?.url, server.contains(page),
              let values = message.body as? [Any], let name = values.first as? String else { return }
        let downloads = Downloader.shared.downloads
        let text = values.count > 1 ? values[1] as? String ?? "" : ""
        do {
            switch name {
            case "setAccount":
                let account = try JSONSerialization.jsonObject(with: Data(text.utf8), options: .fragmentsAllowed) as? [String: Any]
                downloads.setAccount(account?["id"] as? String)
            case "start":
                try downloads.start(text, server: server.origin)
                Downloader.shared.run()
            case "remove": downloads.remove(itemRefs: try JSONDecoder().decode([String].self, from: Data(text.utf8)))
            case "synced": try downloads.synced(text)
            case "refresh": push()
            case "open": open()
            default: break
            }
        } catch { NSLog("Volt: ignored an invalid request from the page: %@", "\(error)") }
    }
}
#endif
