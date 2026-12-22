import SwiftUI
import WebKit

@main
struct VoltApp: App {
    var body: some Scene {
        WindowGroup {
            PlayerWindow()
        }
    }
}

@MainActor
struct PlayerWindow: View {
    @AppStorage("voltServerAddress") private var savedAddress = ""
    @StateObject private var player = Player(websiteDataStore: .default())
    @Environment(\.openURL) private var openURL
    @State private var editingServer = false

    var body: some View {
        Group {
            if player.hasServer {
                playerView
            } else {
                ServerForm(address: savedAddress, connect: connect)
            }
        }
        .onAppear {
            player.openExternalURL = { [openURL] url in openURL(url) }
        }
        .onChange(of: savedAddress) { _ in
            startSavedServer()
        }
        .onAppear(perform: startSavedServer)
        .sheet(isPresented: $editingServer) {
            ServerForm(address: savedAddress, cancel: { editingServer = false }, connect: connect)
        }
    }

    private var playerView: some View {
        VStack(spacing: 0) {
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
                    editingServer = true
                } label: {
                    Label("Server", systemImage: "server.rack")
                }
            }
            .labelStyle(.iconOnly)
            .buttonStyle(.borderless)
            .padding(.horizontal)
            .frame(height: 44)
            Divider()
            ZStack {
                WebSurface(webView: player.webView).id(ObjectIdentifier(player.webView))
                if let error = player.error {
                    VStack(spacing: 16) {
                        Text("Couldn’t open Volt").font(.title2)
                        Text(error).foregroundStyle(.secondary)
                        Button("Try again", action: player.reload)
                        Button("Change server") { editingServer = true }
                    }
                    .multilineTextAlignment(.center)
                    .padding()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(.regularMaterial)
                } else if player.isLoading {
                    ProgressView("Opening Volt").padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
                }
            }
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
private struct WebSurface: UIViewRepresentable {
    let webView: WKWebView

    func makeUIView(context: Context) -> WKWebView { webView }
    func updateUIView(_ webView: WKWebView, context: Context) {}
}
#else
private struct WebSurface: NSViewRepresentable {
    let webView: WKWebView

    func makeNSView(context: Context) -> WKWebView { webView }
    func updateNSView(_ webView: WKWebView, context: Context) {}
}
#endif
