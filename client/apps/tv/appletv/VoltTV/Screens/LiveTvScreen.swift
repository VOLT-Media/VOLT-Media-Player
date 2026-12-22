import SwiftUI

struct LiveTvScreen: View {
    @Environment(Theater.self) private var theater

    var body: some View {
        Loader { try await $0.liveTv(guide: true) } content: { guide in
            if guide.channels.isEmpty {
                Notice(title: "No channels yet", message: "Channels appear here once a tuner or channel list is set up on your server.").focusable()
            } else {
                // Programs end while people read the list.
                TimelineView(.periodic(from: .now, by: 30)) { time in
                    ScrollView {
                        LazyVStack(spacing: 22) {
                            ForEach(guide.channels) { channel in
                                Button { theater.show = .channel(channel, among: guide.channels) } label: { ChannelRow(channel: channel, now: time.date) }
                                    .buttonStyle(RowStyle())
                                    .accessibilityIdentifier("channel.\(channel.name)")
                            }
                        }
                        .padding(.vertical, 40)
                    }
                    .scrollClipDisabled()
                }
            }
        }
    }
}

private struct ChannelRow: View {
    let channel: LiveGuide.Channel
    let now: Date

    var body: some View {
        HStack(spacing: 40) {
            Text(channel.number).font(.headline).foregroundStyle(Theme.accent).frame(width: 110, alignment: .leading)
            Text(channel.name).font(.callout.weight(.semibold)).lineLimit(1).frame(width: 380, alignment: .leading)
            VStack(alignment: .leading, spacing: 8) {
                if let program = channel.program(at: now) {
                    Text(program.title).font(.callout).lineLimit(1)
                    ProgressLine(value: (now.timeIntervalSince1970 * 1000 - program.startsAt) / max(1, program.endsAt - program.startsAt))
                } else { Text("No program information").font(.callout).foregroundStyle(Theme.muted) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Text(channel.next(after: now).map { "\(Date(timeIntervalSince1970: $0.startsAt / 1000).formatted(date: .omitted, time: .shortened))  \($0.title)" } ?? "")
                .font(.caption).foregroundStyle(Theme.muted).lineLimit(1).frame(width: 460, alignment: .leading)
        }
        .foregroundStyle(Theme.text)
        .padding(.horizontal, 36).padding(.vertical, 24)
        .accessibilityElement(children: .combine)
    }
}

private struct RowStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { Row(label: configuration.label) }

    private struct Row<Content: View>: View {
        let label: Content
        @Environment(\.isFocused) private var focused

        var body: some View {
            label.background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.cardRadius))
                .overlay(RoundedRectangle(cornerRadius: Theme.cardRadius).strokeBorder(Theme.line, lineWidth: 2))
                .overlay(RoundedRectangle(cornerRadius: Theme.cardRadius + 6).stroke(Theme.accent, lineWidth: 4).padding(-6).opacity(focused ? 1 : 0))
        }
    }
}
