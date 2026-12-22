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
            Theme.background.ignoresSafeArea()
            if player.hasServer {
                PlayerScreen(player: player, video: player.video, openDownloads: { showingDownloads = true }) { editingServer = true }
            } else {
                VStack {
                    ServerForm(address: savedAddress, connect: connect)
                    DownloadsButton { showingDownloads = true }
                }
            }
        }
        .foregroundStyle(Theme.text)
        .tint(Theme.accent)
        .preferredColorScheme(.dark)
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
            ZStack {
                Theme.background.ignoresSafeArea()
                ServerForm(address: savedAddress, cancel: { editingServer = false }, connect: connect)
            }
            .foregroundStyle(Theme.text)
            .tint(Theme.accent)
            .preferredColorScheme(.dark)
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
                Theme.line.frame(height: 1)
            }
            ZStack {
                if video.isActive { VideoSurface(surface: video.surface) }
                WebSurface(webView: player.webView).id(ObjectIdentifier(player.webView))
                if let error = player.error {
                    VStack(spacing: 16) {
                        Text("Couldn’t open Volt").font(Theme.title(22, relativeTo: .title2))
                        Text(error).foregroundStyle(Theme.muted)
                        Button("Try again", action: player.reload).buttonStyle(PillStyle(prominent: true))
                        DownloadsButton(action: openDownloads)
                        Button("Change server", action: editServer).buttonStyle(PillStyle())
                    }
                    .multilineTextAlignment(.center)
                    .padding()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Theme.background)
                } else if player.isLoading {
                    VStack(spacing: 16) {
                        ProgressView("Opening Volt")
                        // Away from home an address can take a minute to fail, so don't wait for that.
                        DownloadsButton(action: openDownloads)
                    }
                    .padding(24)
                    .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.cardRadius))
                    .overlay(RoundedRectangle(cornerRadius: Theme.cardRadius).strokeBorder(Theme.line))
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
        .tint(Theme.text)
        .padding(.horizontal)
        .frame(height: 44)
        .background(Theme.background)
    }
}

/// Offered wherever the server can't be reached, if there is something to watch.
@MainActor
private struct DownloadsButton: View {
    var action: () -> Void

    var body: some View {
        #if os(iOS)
        if !Downloader.shared.downloads.visible.isEmpty { Button("Watch downloads", action: action).buttonStyle(PillStyle()) }
        #endif
    }
}

/// A button: cyan for the main action, quiet otherwise.
struct PillStyle: ButtonStyle {
    var prominent = false

    func makeBody(configuration: Configuration) -> some View { Pill(configuration: configuration, prominent: prominent) }

    private struct Pill: View {
        let configuration: Configuration
        let prominent: Bool
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            configuration.label
                .font(.subheadline.weight(prominent ? .bold : .semibold))
                .multilineTextAlignment(.center)
                .padding(.horizontal, 20).padding(.vertical, 8)
                .frame(minHeight: 44)
                .foregroundStyle(prominent ? Theme.background : Theme.text)
                .background(fill, in: Capsule())
                .overlay(Capsule().strokeBorder(prominent ? .clear : Theme.line))
                .contentShape(Capsule())
                .opacity(enabled ? 1 : 0.5)
        }

        private var fill: Color {
            if prominent { return configuration.isPressed ? Theme.accentPressed : Theme.accent }
            return configuration.isPressed ? Theme.line : Theme.surface
        }
    }
}

private struct ServerForm: View {
    @State var address: String
    @FocusState private var typing: Bool
    var cancel: (() -> Void)?
    var connect: (ServerAddress) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Connect to Volt").font(Theme.title(26))
            Text("Enter the address of your Volt server.").foregroundStyle(Theme.muted)
            VStack(alignment: .leading, spacing: 8) {
                Text("Server address").font(.footnote.weight(.semibold)).foregroundStyle(Theme.muted).accessibilityHidden(true)
                addressField
                    .textFieldStyle(.plain)
                    .focused($typing)
                    .padding(.horizontal, 14).padding(.vertical, 8)
                    .frame(minHeight: 46)
                    .background(Theme.background, in: RoundedRectangle(cornerRadius: Theme.fieldRadius))
                    .overlay(RoundedRectangle(cornerRadius: Theme.fieldRadius)
                        .strokeBorder(typing ? Theme.accent : Theme.line, lineWidth: typing ? 2 : 1))
                    .onSubmit(submit)
            }
            if !address.isEmpty && ServerAddress(address) == nil {
                Text("Enter the server address, including its port if needed. Servers outside your home network need https://.")
                    .font(.footnote)
                    .foregroundStyle(Theme.warning)
            }
            HStack(spacing: 12) {
                Button("Connect", action: submit)
                    .buttonStyle(PillStyle(prominent: true))
                    .disabled(ServerAddress(address) == nil)
                if let cancel {
                    Button("Cancel", action: cancel).buttonStyle(PillStyle())
                }
            }
        }
        .padding(24)
        .frame(maxWidth: 480)
        #if os(macOS)
        .frame(minWidth: 420)
        #endif
    }

    private var addressField: some View {
        let field = TextField("Server address", text: $address, prompt: Text(verbatim: "https://volt.example.com").foregroundColor(Theme.muted))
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
