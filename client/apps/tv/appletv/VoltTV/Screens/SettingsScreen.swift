import SwiftUI

struct SettingsScreen: View {
    @Environment(AppModel.self) private var model
    @State private var leaving = false

    var body: some View {
        @Bindable var model = model
        let choices = model.preferences
        Form {
            Section("Account") {
                LabeledContent("Signed in as", value: model.account?.displayName ?? "")
                Button("Switch account", action: model.showAccounts)
                Button("Sign out") { leaving = true }
            }
            Section("Playback") {
                Picker("Picture quality on this Apple TV", selection: $model.quality) {
                    ForEach(Quality.choices, id: \.self) { Text($0.name).tag($0) }
                }
                Picker("Audio language", selection: saved("audioLanguage", choices.audioLanguage)) {
                    Text("As the file suggests").tag("")
                    languages
                }
                Toggle("Skip intros by themselves", isOn: Binding(get: { choices.skipIntrosAlways }, set: { model.update(["skipIntros": $0 ? "always" : "ask"]) }))
            }
            Section("Subtitles") {
                Picker("Show subtitles", selection: saved("subtitleMode", choices.mode.rawValue)) {
                    ForEach(PlayerPreferences.Mode.allCases, id: \.rawValue) { Text($0.name).tag($0.rawValue) }
                }
                Picker("Subtitle language", selection: saved("subtitleLanguage", choices.subtitleLanguage)) {
                    Text("Any").tag("")
                    languages
                }
                Picker("Size", selection: saved("subtitleSize", choices.size.rawValue)) {
                    ForEach(PlayerPreferences.Size.allCases, id: \.rawValue) { Text($0.name).tag($0.rawValue) }
                }
                Picker("Color", selection: saved("subtitleColor", choices.color.rawValue)) {
                    ForEach(PlayerPreferences.Color.allCases, id: \.rawValue) { Text($0.rawValue.capitalized).tag($0.rawValue) }
                }
                Picker("Background", selection: saved("subtitleBackground", choices.background.rawValue)) {
                    ForEach(PlayerPreferences.Background.allCases, id: \.rawValue) { Text($0.rawValue.capitalized).tag($0.rawValue) }
                }
                Picker("Position", selection: saved("subtitlePosition", choices.position.rawValue)) {
                    ForEach(PlayerPreferences.Position.allCases, id: \.rawValue) { Text($0.rawValue.capitalized).tag($0.rawValue) }
                }
            }
            Section("Server") {
                LabeledContent(model.serverName, value: model.saved.origin?.absoluteString ?? "")
                Button("Use another server", action: model.changeServer)
                LabeledContent("Version", value: Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")
            }
        }
        .pickerStyle(.navigationLink)
        .frame(maxWidth: 1300)
        .confirmationDialog("Sign out of this Apple TV?", isPresented: $leaving, titleVisibility: .visible) {
            Button("Sign out", role: .destructive) { Task { await model.signOut() } }
            Button("Cancel", role: .cancel) {}
        }
    }

    private var languages: some View {
        ForEach(Language.offered, id: \.self) { Text(Language.name($0) ?? $0).tag($0) }
    }

    /// Saved for this person on the server, so their other screens follow. An empty choice clears it.
    private func saved(_ key: String, _ value: String?) -> Binding<String> {
        Binding(get: { value ?? "" }, set: { model.update([key: $0]) })
    }
}
