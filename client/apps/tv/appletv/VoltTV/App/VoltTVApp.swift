import SwiftUI

@main
struct VoltTVApp: App {
    @State private var model = AppModel()

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .preferredColorScheme(.dark)
                .tint(Theme.accent)
                .task { await model.open() }
        }
    }
}

struct RootView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        ZStack {
            Theme.background.ignoresSafeArea()
            switch model.stage {
            case .opening: ProgressView("Opening VOLT")
            case .connect: ConnectScreen()
            case .approval(let request): ApprovalScreen(request: request)
            case .ownerSetup: OwnerSetupScreen()
            case .accounts: AccountsScreen()
            case .signIn: SignInScreen()
            case .unavailable(let message): UnavailableScreen(message: message)
            // A different person gets fresh screens, with nothing left over from the last one.
            case .ready(let userId): MainScreen().id(userId)
            }
        }
    }
}
