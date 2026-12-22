import SwiftUI
import WebKit

@main
struct VoltApp: App {
    #if os(iOS)
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    #endif

    init() {
        Alerts.shared.start()
    }

    var body: some Scene {
        #if os(iOS)
        WindowGroup {
            PlayerWindow()
        }
        .backgroundTask(.appRefresh(Alerts.backgroundTask)) {
            await Alerts.shared.scheduleBackgroundCheck()
            await Alerts.shared.check()
        }
        #else
        WindowGroup {
            PlayerWindow()
        }
        #endif
    }
}

@MainActor
struct PlayerWindow: View {
    @AppStorage("voltServerAddress") private var savedAddress = ""
    @StateObject private var player = Player(websiteDataStore: .default())
    @Environment(\.openURL) private var openURL
    @Environment(\.scenePhase) private var scenePhase
    @State private var editingServer = false
    @State private var showingDownloads = false

    var body: some View {
        // One container, so that what is attached to it outlives the change from form to player.
        ZStack {
            if player.hasServer {
                PlayerScreen(player: player, video: player.video, openDownloads: { showingDownloads = true }) { editingServer = true }
            } else {
                VStack {
                    ServerForm(address: savedAddress, connect: connect)
                    DownloadsButton { showingDownloads = true }
                }
            }
        }
        #if os(iOS)
        .fullScreenCover(isPresented: $showingDownloads) { DownloadsView() }
        .onAppear {
            player.downloads.open = { [weak player] in
                // The page can't tell that its video ended, so it starts afresh.
                if player?.video.isActive == true { player?.reload() }
                showingDownloads = true
            }
            player.uncoverPage = {
                OfflinePlayer.shared.close()
                showingDownloads = false
            }
            #if DEBUG
            // Nothing can press buttons in a simulator, so tools/native-smoke asks this way.
            if let itemRef = UserDefaults.standard.string(forKey: "voltPlayDownload"),
               let item = Downloader.shared.downloads.visible.first(where: { $0.itemRef == itemRef }) {
                showingDownloads = true
                DispatchQueue.main.asyncAfter(deadline: .now() + 8) { OfflinePlayer.shared.play(item.id) }
            }
            #endif
        }
        #endif
        .onAppear {
            player.openExternalURL = { [openURL] url in openURL(url) }
        }
        .onChange(of: savedAddress) { _ in
            startSavedServer()
        }
        .onAppear(perform: startSavedServer)
        #if os(iOS)
        .onChange(of: scenePhase) { phase in
            if phase == .background { Alerts.shared.scheduleBackgroundCheck() }
        }
        #endif
        .sheet(isPresented: $editingServer) {
            ServerForm(address: savedAddress, cancel: { editingServer = false }, connect: connect)
        }
    }

    private func startSavedServer() {
        if let server = ServerAddress(savedAddress) {
            player.connect(to: server)
        }
    }

    private func connect(_ server: ServerAddress) {
        savedAddress = server.origin.absoluteString
        player.connect(to: server)
        editingServer = false
    }
}

/// The page, with native video beneath it. Fullscreen leaves only those two.
@MainActor
private struct PlayerScreen: View {
    @ObservedObject var player: Player
    @ObservedObject var video: NativeVideo
    var openDownloads: () -> Void
    var editServer: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            if !video.isFullscreen {
                toolbar
                Divider()
            }
            ZStack {
                if video.isActive { VideoSurface(surface: video.surface) }
                WebSurface(webView: player.webView).id(ObjectIdentifier(player.webView))
                if let error = player.error {
                    VStack(spacing: 16) {
                        Text("Couldn’t open Volt").font(.title2)
                        Text(error).foregroundStyle(.secondary)
                        Button("Try again", action: player.reload)
                        DownloadsButton(action: openDownloads)
                        Button("Change server", action: editServer)
                    }
                    .multilineTextAlignment(.center)
                    .padding()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(.regularMaterial)
                } else if player.isLoading {
                    VStack(spacing: 16) {
                        ProgressView("Opening Volt")
                        // Away from home an address can take a minute to fail, so don't wait for that.
                        DownloadsButton(action: openDownloads)
                    }
                    .padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
                }
            }
            .ignoresSafeArea(edges: video.isFullscreen ? .all : [])
            .background(video.isActive ? Color.black : Color.clear, ignoresSafeAreaEdges: .bottom)
        }
        #if os(iOS)
        .statusBarHidden(video.isFullscreen)
        .persistentSystemOverlays(video.isFullscreen ? .hidden : .automatic)
        #endif
    }

    private var toolbar: some View {
        HStack(spacing: 18) {
            Button(action: player.goBack) {
                Label("Back", systemImage: "chevron.left")
            }
            .disabled(!player.canGoBack)
            Button(action: player.reload) {
                Label("Reload", systemImage: "arrow.clockwise")
            }
            Spacer()
            Button {
                editServer()
            } label: {
                Label("Server", systemImage: "server.rack")
            }
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.borderless)
        .padding(.horizontal)
        .frame(height: 44)
    }
}

/// Offered wherever the server can't be reached, if there is something to watch.
@MainActor
private struct DownloadsButton: View {
    var action: () -> Void

    var body: some View {
        #if os(iOS)
        if !Downloader.shared.downloads.visible.isEmpty { Button("Watch downloads", action: action) }
        #endif
    }
}

private struct ServerForm: View {
    @State var address: String
    var cancel: (() -> Void)?
    var connect: (ServerAddress) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Connect to Volt").font(.title)
            Text("Enter the address of your Volt server.").foregroundStyle(.secondary)
            addressField
                .textFieldStyle(.roundedBorder)
                .onSubmit(submit)
            if !address.isEmpty && ServerAddress(address) == nil {
                Text("Enter the server address, including its port if needed. Servers outside your home network need https://.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
            HStack {
                if let cancel {
                    Button("Cancel", action: cancel)
                }
                Spacer()
                Button("Connect", action: submit)
                    .buttonStyle(.borderedProminent)
                    .disabled(ServerAddress(address) == nil)
            }
        }
        .padding(24)
        .frame(maxWidth: 480)
        #if os(macOS)
        .frame(minWidth: 420)
        #endif
    }

    private var addressField: some View {
        let field = TextField("Server address", text: $address, prompt: Text("https://volt.example.com"))
            .autocorrectionDisabled()
        #if os(iOS)
        return field.keyboardType(.URL).textInputAutocapitalization(.never)
        #else
        return field
        #endif
    }

    private func submit() {
        if let server = ServerAddress(address) {
            connect(server)
        }
    }
}

#if os(iOS)
private struct VideoSurface: UIViewRepresentable {
    let surface: PlayerSurface

    func makeUIView(context: Context) -> PlayerSurface { surface }
    func updateUIView(_ surface: PlayerSurface, context: Context) {}
}

private struct WebSurface: UIViewRepresentable {
    let webView: WKWebView

    func makeUIView(context: Context) -> WKWebView { webView }
    func updateUIView(_ webView: WKWebView, context: Context) {}
}
#else
private struct VideoSurface: NSViewRepresentable {
    let surface: PlayerSurface

    func makeNSView(context: Context) -> PlayerSurface { surface }
    func updateNSView(_ surface: PlayerSurface, context: Context) {}
}

private struct WebSurface: NSViewRepresentable {
    let webView: WKWebView

    func makeNSView(context: Context) -> WKWebView { webView }
    func updateNSView(_ webView: WKWebView, context: Context) {}
}
#endif
