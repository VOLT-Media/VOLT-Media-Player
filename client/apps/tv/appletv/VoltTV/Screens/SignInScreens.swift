import SwiftUI

/// The words and controls in the middle of the screens before Home.
private struct Panel<Content: View>: View {
    let title: String
    var message: String?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 32) {
            Text("VOLT").font(Theme.title(34, relativeTo: .headline)).foregroundStyle(Theme.accent)
            Text(title).font(Theme.title(52))
            if let message { Text(message).foregroundStyle(Theme.muted) }
            content
        }
        .frame(maxWidth: 1100, alignment: .leading)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// Under a wide text field, Down goes to whatever is nearest its middle. One button per row makes that the first one.
private struct FormButtons<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View { VStack(alignment: .leading, spacing: 24) { content } }
}

private extension View {
    /// The system draws an empty field almost black, which disappears on this background.
    func visibleField() -> some View { background(Theme.surface, in: Capsule()).overlay(Capsule().strokeBorder(Theme.line, lineWidth: 2)) }
}

private struct RetryButtons: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        HStack(spacing: 24) {
            Button("Try again") { Task { await model.tryAgain() } }.buttonStyle(ActionStyle(prominent: true))
            Button("Use another server", action: model.changeServer).buttonStyle(ActionStyle())
        }
    }
}

struct ConnectScreen: View {
    @Environment(AppModel.self) private var model
    @State private var address = ""
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        Panel(title: "Connect to your server",
              message: "Type the address of the computer that runs VOLT. In VOLT on that computer, it’s under Server settings → Remote access.") {
            TextField("192.168.1.20", text: $address)
                .keyboardType(.URL).textContentType(.URL).autocorrectionDisabled().textInputAutocapitalization(.never)
                .onSubmit(connect)
                .accessibilityIdentifier("serverAddress")
                .visibleField()
            Problem(text: problem)
            FormButtons {
                Button(busy ? "Connecting…" : "Connect", action: connect).buttonStyle(ActionStyle(prominent: true)).disabled(address.isEmpty || busy)
                if model.client != nil { Button("Cancel") { Task { await model.open() } }.buttonStyle(ActionStyle()).disabled(busy) }
            }
        }
        .onAppear { address = model.saved.origin?.absoluteString ?? "" }
    }

    private func connect() {
        guard !busy, !address.isEmpty else { return }
        busy = true
        problem = nil
        Task {
            problem = await model.connect(to: address)
            busy = false
        }
    }
}

struct ApprovalScreen: View {
    let request: Authorization
    @Environment(AppModel.self) private var model

    var body: some View {
        if request.state == "PENDING" {
            Panel(title: "Ask the owner to approve this Apple TV",
                  message: "The person who runs this server can approve it under Server settings → Devices, after checking this code:") {
                Text(request.pairingCode ?? "").font(.system(size: 96, weight: .bold, design: .monospaced)).foregroundStyle(Theme.accent)
                HStack(spacing: 20) { ProgressView(); Text("Waiting for approval…").foregroundStyle(Theme.muted) }
                Button("Use another server", action: model.changeServer).buttonStyle(ActionStyle())
            }
        } else {
            Panel(title: "This Apple TV isn’t allowed in",
                  message: "The owner of this server turned it down or took back its access. Ask them to allow it, then try again.") { RetryButtons() }
        }
    }
}

struct OwnerSetupScreen: View {
    var body: some View {
        Panel(title: "Finish setting up your server first",
              message: "This VOLT server has no owner yet. Open VOLT on the computer it runs on, create the owner’s account there, then come back.") { RetryButtons() }
    }
}

struct UnavailableScreen: View {
    let message: String
    @Environment(AppModel.self) private var model

    var body: some View {
        Panel(title: "Can’t open \(model.serverName)", message: message) { RetryButtons() }
    }
}

struct AccountsScreen: View {
    @Environment(AppModel.self) private var model
    @State private var locked: Account?
    @State private var pin = ""
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        if let locked {
            Panel(title: "Enter \(locked.displayName)’s PIN", message: "Forgot it? The person who runs this server can clear it on the Users page.") {
                SecureField("PIN", text: $pin).keyboardType(.numberPad).onSubmit { open(locked) }.accessibilityIdentifier("pin").visibleField()
                Problem(text: problem)
                FormButtons {
                    Button("Continue") { open(locked) }.buttonStyle(ActionStyle(prominent: true)).disabled(pin.isEmpty || busy)
                    Button("Back", action: unlockSomeoneElse).buttonStyle(ActionStyle())
                }
            }
            .onExitCommand(perform: unlockSomeoneElse)
        } else {
            VStack(spacing: 60) {
                Text("Who’s watching?").font(Theme.title(52))
                HStack(alignment: .top, spacing: 48) {
                    ForEach(model.saved.accounts) { account in
                        PersonButton(name: account.displayName, symbol: nil) { open(account) }
                    }
                    PersonButton(name: "Someone else", symbol: "plus", action: model.addAccount)
                }
                .focusSection()
                Problem(text: problem)
                Button("Use another server", action: model.changeServer).buttonStyle(ActionStyle())
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func unlockSomeoneElse() {
        locked = nil
        pin = ""
        problem = nil
    }

    private func open(_ account: Account) {
        guard !busy else { return }
        busy = true
        problem = nil
        Task {
            let error = await model.switchTo(account, pin: pin.isEmpty ? nil : pin)
            busy = false
            guard let error else { return }
            if error.code?.contains("PIN") == true {
                if locked != nil { problem = error.localizedDescription }
                locked = account
                pin = ""
            } else { problem = error.localizedDescription }
        }
    }
}

private struct PersonButton: View {
    let name: String
    let symbol: String?
    let action: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        Button(action: action) {
            VStack(spacing: 28) {
                Circle().fill(Theme.surface).frame(width: 200, height: 200)
                    .overlay {
                        if let symbol { Image(systemName: symbol).font(.title) }
                        else { Text(name.prefix(1).uppercased()).font(.system(size: 80, weight: .bold)) }
                    }
                    .focusRing(focused, radius: 100)
                Text(name).font(.callout).lineLimit(1).frame(maxWidth: 260)
            }
            .foregroundStyle(Theme.text)
        }
        .buttonStyle(PlainPress())
        .focused($focused)
        .accessibilityLabel(name)
    }
}

/// A code to approve on a phone comes first. Typing a password with a remote is slow.
struct SignInScreen: View {
    @State private var typing = false

    var body: some View {
        if typing {
            PasswordForm { typing = false }.onExitCommand { typing = false }
        } else { QuickConnectForm { typing = true } }
    }
}

private struct QuickConnectForm: View {
    let usePassword: () -> Void
    @Environment(AppModel.self) private var model
    @State private var request: QuickConnect?
    @State private var problem: String?
    @State private var attempt = 0

    var body: some View {
        HStack(spacing: 90) {
            Group {
                if let request, let origin = model.client?.origin {
                    QRCode(text: "\(origin.absoluteString)/player/link?code=\(request.code)").accessibilityLabel("Code to scan with your phone")
                } else { RoundedRectangle(cornerRadius: Theme.cardRadius).fill(Theme.surface) }
            }
            .frame(width: 460, height: 460)
            VStack(alignment: .leading, spacing: 28) {
                Text("VOLT").font(Theme.title(34, relativeTo: .headline)).foregroundStyle(Theme.accent)
                Text("Sign in with your phone").font(Theme.title(52))
                Text("Scan the code with a phone or computer that’s signed in to VOLT. Or open Settings → Sign in a device there, and enter:")
                    .foregroundStyle(Theme.muted)
                Text(request?.spacedCode ?? "··· ···").font(.system(size: 88, weight: .bold, design: .monospaced)).foregroundStyle(Theme.accent)
                    .accessibilityIdentifier("quickConnectCode")
                Problem(text: problem)
                HStack(spacing: 24) {
                    if problem != nil { Button("Get a new code") { attempt += 1 }.buttonStyle(ActionStyle(prominent: true)) }
                    Button("Use a password", action: usePassword).buttonStyle(ActionStyle())
                    if model.saved.accounts.isEmpty { Button("Use another server", action: model.changeServer).buttonStyle(ActionStyle()) }
                    else { Button("Back", action: model.showAccounts).buttonStyle(ActionStyle()) }
                }
            }
            .frame(maxWidth: 900, alignment: .leading)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .task(id: attempt) { await run() }
    }

    private func run() async {
        guard let client = model.client else { return }
        problem = nil
        while !Task.isCancelled {
            do {
                let current = try await client.startQuickConnect()
                request = current
                // Codes last ten minutes. After that the loop shows a fresh one.
                while true {
                    try await Task.sleep(for: .seconds(3))
                    let status: QuickConnect?
                    do { status = try await client.quickConnectStatus(current.secret) } catch VoltError.offline { continue }
                    guard let status else { break }
                    if status.authenticated {
                        return await model.finishSignIn(try await client.signIn(quickConnect: current.secret))
                    }
                }
            } catch {
                problem = model.report(error)
                return
            }
        }
    }
}

private struct PasswordForm: View {
    let back: () -> Void
    @Environment(AppModel.self) private var model
    @State private var username = ""
    @State private var password = ""
    @State private var pin = ""
    @State private var code = ""
    @State private var needsPin = false
    @State private var needsCode = false
    @State private var problem: String?
    @State private var busy = false

    var body: some View {
        Panel(title: "Sign in to \(model.serverName)") {
            TextField("Username", text: $username).textContentType(.username).autocorrectionDisabled().textInputAutocapitalization(.never)
                .accessibilityIdentifier("username").visibleField()
            SecureField("Password", text: $password).textContentType(.password).accessibilityIdentifier("password").visibleField()
            if needsPin { SecureField("Account PIN", text: $pin).keyboardType(.numberPad).visibleField() }
            if needsCode { TextField("Two-step code", text: $code).textContentType(.oneTimeCode).autocorrectionDisabled().visibleField() }
            Problem(text: problem)
            FormButtons {
                Button(busy ? "Signing in…" : "Sign in", action: submit).buttonStyle(ActionStyle(prominent: true))
                    .disabled(username.isEmpty || password.isEmpty || busy)
                Button("Use your phone instead", action: back).buttonStyle(ActionStyle())
            }
        }
    }

    private func submit() {
        guard !busy, let client = model.client else { return }
        busy = true
        problem = nil
        Task {
            defer { busy = false }
            do {
                let account = try await client.signIn(username: username.trimmingCharacters(in: .whitespaces), password: password,
                                                      pin: pin.isEmpty ? nil : pin, twoFactorCode: code.isEmpty ? nil : code)
                await model.finishSignIn(account)
            } catch {
                let kind = (error as? VoltError)?.code ?? ""
                if kind.contains("PIN"), !needsPin {
                    needsPin = true
                    problem = "This account has a PIN. Enter it too."
                } else if kind == "TWO_FACTOR_REQUIRED" {
                    needsCode = true
                    problem = "Enter the code from your authenticator app."
                } else { problem = model.report(error) }
            }
        }
    }
}
