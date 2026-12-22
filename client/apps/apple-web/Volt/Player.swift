import SwiftUI
import WebKit

@MainActor
final class Player: NSObject, ObservableObject, WKNavigationDelegate, WKUIDelegate {
    @Published private(set) var hasServer = false
    @Published private(set) var canGoBack = false
    @Published private(set) var isLoading = false
    @Published private(set) var error: String?
    var openExternalURL: ((URL) -> Void)?
    /// Clears away what covers the page when an alert leads to it.
    var uncoverPage: () -> Void = {}

    @Published private(set) var webView: WKWebView
    let video = NativeVideo()
    #if os(iOS)
    let downloads = DownloadsBridge()
    #endif
    private let websiteDataStore: WKWebsiteDataStore
    private var server: ServerAddress?
    private var navigation: WKNavigation?
    private var backObservation: NSKeyValueObservation?
    /// The page of an alert that was pressed before a server was open.
    private var requestedLink: String?

    init(websiteDataStore: WKWebsiteDataStore) {
        self.websiteDataStore = websiteDataStore
        webView = Self.makeWebView(websiteDataStore: websiteDataStore, video: video)
        super.init()
        video.isServerPage = { [weak self] url in self?.server?.contains(url) == true }
        #if os(iOS)
        downloads.server = { [weak self] in self?.server }
        #endif
        Alerts.shared.isServerPage = { [weak self] url in self?.server?.contains(url) == true }
        Alerts.shared.open = { [weak self] link in self?.open(link) }
        configureWebView()
    }

    private static func makeWebView(websiteDataStore: WKWebsiteDataStore, video: NativeVideo) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = websiteDataStore
        configuration.userContentController.add(NativeVideo.MessageRelay(video), name: NativeVideo.handlerName)
        configuration.userContentController.addUserScript(WKUserScript(
            source: NativeVideo.bridgeScript(.current), injectionTime: .atDocumentStart, forMainFrameOnly: true))
        configuration.userContentController.add(Alerts.MessageRelay(), name: Alerts.handlerName)
        configuration.userContentController.addUserScript(WKUserScript(
            source: Alerts.bridgeScript, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        if #available(iOS 17.0, macOS 14.0, *) {
            // The page follows native playback and starts the next episode while out of sight.
            configuration.preferences.inactiveSchedulingPolicy = .none
        }
        #if os(iOS)
        configuration.allowsInlineMediaPlayback = true
        configuration.allowsPictureInPictureMediaPlayback = true
        #endif
        configuration.mediaTypesRequiringUserActionForPlayback = []
        configuration.preferences.isElementFullscreenEnabled = true
        return WKWebView(frame: .zero, configuration: configuration)
    }

    private func configureWebView() {
        video.attach(to: webView)
        #if os(iOS)
        downloads.attach(to: webView)
        #endif
        Alerts.shared.webView = webView
        webView.navigationDelegate = self
        webView.uiDelegate = self
        webView.allowsBackForwardNavigationGestures = true
        backObservation = webView.observe(\.canGoBack, options: [.new]) { [weak self] _, _ in
            Task { @MainActor [weak self] in
                self?.refreshBackState()
            }
        }
    }

    func connect(to server: ServerAddress) {
        guard server != self.server else { return }
        if self.server != nil {
            webView.navigationDelegate = nil
            webView.uiDelegate = nil
            webView.stopLoading()
            video.end()
            webView = Self.makeWebView(websiteDataStore: websiteDataStore, video: video)
            configureWebView()
        }
        self.server = server
        hasServer = true
        canGoBack = false
        Alerts.shared.serverOpened()
        load(URLRequest(url: requestedLink.flatMap { URL(string: $0, relativeTo: server.player) } ?? server.player))
        requestedLink = nil
    }

    /// Opens a page of the server, such as the one an alert is about.
    func open(_ link: String) {
        uncoverPage()
        guard let server, let url = URL(string: link, relativeTo: server.player) else {
            requestedLink = link
            return
        }
        guard error == nil, !isLoading, let argument = try? String(data: JSONEncoder().encode([link]), encoding: .utf8) else {
            load(URLRequest(url: url))
            return
        }
        // The page moves there by itself when it can, without loading again.
        webView.evaluateJavaScript("(link => window.__voltOpenAlert ? window.__voltOpenAlert(link) : location.assign(link))(...\(argument)); null",
                                   completionHandler: nil)
    }

    func reload() {
        guard let server else { return }
        if error == nil, let current = webView.url, server.contains(current) {
            navigation = webView.reload()
        } else {
            load(URLRequest(url: server.player, cachePolicy: .reloadIgnoringLocalCacheData))
        }
    }

    func goBack() {
        guard let previous = webView.backForwardList.backItem,
              server?.contains(previous.url) == true else { return }
        navigation = webView.go(to: previous)
    }

    private func load(_ request: URLRequest) {
        error = nil
        isLoading = true
        navigation = webView.load(request)
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard let url = action.request.url else {
            decisionHandler(.cancel)
            return
        }
        if action.targetFrame?.isMainFrame == false || server?.contains(url) == true {
            decisionHandler(.allow)
            return
        }
        if action.navigationType == .linkActivated, ["http", "https"].contains(url.scheme?.lowercased() ?? "") {
            openExternalURL?(url)
        }
        decisionHandler(.cancel)
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if action.targetFrame == nil, let url = action.request.url, server?.contains(url) == true {
            load(action.request)
        }
        return nil
    }

    #if os(macOS)
    /// macOS web views ignore file inputs unless the app shows the panel itself.
    func webView(_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters,
                 initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping ([URL]?) -> Void) {
        guard server?.contains(frame.request.url ?? URL(fileURLWithPath: "/")) == true else {
            completionHandler(nil)
            return
        }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = parameters.allowsMultipleSelection
        panel.canChooseDirectories = parameters.allowsDirectories
        panel.canChooseFiles = true
        panel.begin { response in
            completionHandler(response == .OK ? panel.urls : nil)
        }
    }
    #endif

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        self.navigation = navigation
        error = nil
        isLoading = true
    }

    /// A new page starts with nothing playing; the one before it could not say goodbye.
    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        video.end()
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard self.navigation === navigation else { return }
        isLoading = false
        refreshBackState()
    }

    private func refreshBackState() {
        canGoBack = webView.backForwardList.backItem.map { server?.contains($0.url) == true } ?? false
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        showFailure(error, for: navigation)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        showFailure(error, for: navigation)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        video.end()
        isLoading = false
        error = "The web player closed unexpectedly."
    }

    private func showFailure(_ error: Error, for navigation: WKNavigation?) {
        guard self.navigation === navigation else { return }
        isLoading = false
        // A load the app replaced or refused itself is not a failure to show.
        let code = (error as NSError).code
        if code == NSURLErrorCancelled || (error as NSError).domain == "WebKitErrorDomain" && code == 102 { return }
        self.error = error.localizedDescription
    }
}
