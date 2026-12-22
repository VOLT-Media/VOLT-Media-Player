import CoreImage.CIFilterBuiltins
import ImageIO
import SwiftUI

enum Theme {
    static let accent = Color(red: 0x5F / 255, green: 0xD3 / 255, blue: 0xD0 / 255)
    static let background = Color(red: 0x0B / 255, green: 0x0C / 255, blue: 0x12 / 255)
    static let surface = Color(red: 0x19 / 255, green: 0x2B / 255, blue: 0x35 / 255)
    static let text = Color(red: 0xF4 / 255, green: 0xF5 / 255, blue: 0xF0 / 255)
    static let muted = Color(red: 0x9A / 255, green: 0xAE / 255, blue: 0xB6 / 255)
    static let warning = Color(red: 1, green: 0.7, blue: 0.6)
}

/// The one cyan ring that shows where the remote is.
private struct FocusRing: ViewModifier {
    let focused: Bool
    let radius: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content
            .overlay(RoundedRectangle(cornerRadius: radius + 7).stroke(Theme.accent, lineWidth: 5).padding(-7).opacity(focused ? 1 : 0))
            .scaleEffect(focused && !reduceMotion ? 1.05 : 1)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: focused)
    }
}

extension View {
    func focusRing(_ focused: Bool, radius: CGFloat = 14) -> some View { modifier(FocusRing(focused: focused, radius: radius)) }
}

/// A plain button: solid while focused, and quiet otherwise.
struct ActionStyle: ButtonStyle {
    var prominent = false

    func makeBody(configuration: Configuration) -> some View { Label(configuration: configuration, prominent: prominent) }

    private struct Label: View {
        let configuration: Configuration
        let prominent: Bool
        @Environment(\.isFocused) private var focused
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            configuration.label
                .font(.callout.weight(.semibold))
                .lineLimit(1)
                .padding(.horizontal, 32).padding(.vertical, 18)
                .foregroundStyle(focused ? Color.black : Theme.text)
                .background(focused ? Theme.text : prominent ? Theme.accent.opacity(0.35) : Theme.surface, in: RoundedRectangle(cornerRadius: 14))
                .focusRing(focused)
                .opacity(enabled ? configuration.isPressed ? 0.7 : 1 : 0.4)
        }
    }
}

/// No system highlight, for buttons that draw their own.
struct PlainPress: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { configuration.label.opacity(configuration.isPressed ? 0.7 : 1) }
}

/// Artwork or a person's photo from the server, with the name in its place until it arrives.
struct Artwork: View {
    let path: String?
    let name: String
    var width: CGFloat = 400
    @Environment(AppModel.self) private var model
    @State private var image: UIImage?

    var body: some View {
        Color.clear.overlay {
            if let image {
                Image(uiImage: image).resizable().scaledToFill()
            } else {
                Theme.surface.overlay(Text(name).font(.caption).foregroundStyle(Theme.muted).multilineTextAlignment(.center).lineLimit(4).padding(12))
            }
        }
        .clipped()
        .accessibilityHidden(true)
        .task(id: path) {
            image = path.flatMap { ImageStore.cached($0, width) }
            guard image == nil, let path, let client = model.client else { return }
            let loaded = await ImageStore.load(path, width: width, from: client)
            if !Task.isCancelled { image = loaded }
        }
    }
}

enum ImageStore {
    private static let cache: NSCache<NSString, UIImage> = {
        let cache = NSCache<NSString, UIImage>()
        cache.totalCostLimit = 150_000_000
        return cache
    }()

    static func cached(_ path: String, _ width: CGFloat) -> UIImage? { cache.object(forKey: "\(Int(width)) \(path)" as NSString) }

    /// Decodes at the size it is shown. A wall of full-size posters is more than an Apple TV can hold.
    static func load(_ path: String, width: CGFloat, from client: VoltClient) async -> UIImage? {
        guard let (data, response) = try? await client.file(path), response.statusCode == 200 else { return nil }
        let image = await Task.detached(priority: .utility) { () -> UIImage? in
            guard let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary) else { return nil }
            let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceShouldCacheImmediately: true,
                                            kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: width * 3]
            return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary).map { UIImage(cgImage: $0) }
        }.value
        if let image, let bitmap = image.cgImage {
            cache.setObject(image, forKey: "\(Int(width)) \(path)" as NSString, cost: bitmap.bytesPerRow * bitmap.height)
        }
        return image
    }
}

/// Artwork that OK plays. Holding OK opens its details, and Play/Pause plays it too.
struct Card: View {
    enum Shape {
        case poster, wide, person

        var size: CGSize {
            switch self {
            case .poster: return CGSize(width: 228, height: 342)
            case .wide: return CGSize(width: 400, height: 225)
            case .person: return CGSize(width: 190, height: 190)
            }
        }
        var radius: CGFloat { self == .person ? size.width / 2 : 14 }
    }
    let shape: Shape
    let title: String
    var subtitle: String?
    let artwork: String?
    var progress: Double?
    var watched = false
    var hold: (() -> Void)?
    var focusChanged: ((Bool) -> Void)?
    let select: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            Artwork(path: artwork, name: title, width: shape.size.width)
                .frame(width: shape.size.width, height: shape.size.height)
                .overlay(alignment: .bottom) { if let progress { ProgressLine(value: progress).padding(12) } }
                .overlay(alignment: .topTrailing) { if watched { WatchedMark().padding(10) } }
                .clipShape(RoundedRectangle(cornerRadius: shape.radius))
                .focusRing(focused, radius: shape.radius)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.caption.weight(.semibold)).lineLimit(1)
                Text(subtitle ?? " ").font(.caption2).foregroundStyle(Theme.muted).lineLimit(1)
            }
            .frame(width: shape.size.width, alignment: .leading)
        }
        .contentShape(Rectangle())
        .focusable()
        .focused($focused)
        .onChange(of: focused) { _, now in focusChanged?(now) }
        .onTapGesture(perform: select)
        .onLongPressGesture(minimumDuration: 0.5) { (hold ?? select)() }
        .onPlayPauseCommand(perform: select)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(spokenName)
        .accessibilityAddTraits(.isButton)
        .accessibilityHint(hold == nil ? "" : "Hold for details")
        .accessibilityIdentifier("card.\(title)")
        .accessibilityAction { select() }
        .accessibilityAction(named: "Details") { (hold ?? select)() }
    }

    private var spokenName: String {
        var parts = [title]
        if let subtitle { parts.append(subtitle) }
        if watched { parts.append("Watched") }
        if let progress { parts.append("\(Int(progress * 100)) percent watched") }
        return parts.joined(separator: ", ")
    }
}

struct ProgressLine: View {
    let value: Double

    var body: some View {
        GeometryReader { area in
            Capsule().fill(.white.opacity(0.35))
            Capsule().fill(Theme.accent).frame(width: max(6, area.size.width * value))
        }
        .frame(height: 6)
    }
}

struct WatchedMark: View {
    var body: some View {
        Image(systemName: "checkmark").font(.caption2.bold()).foregroundStyle(.black).padding(8).background(Theme.accent, in: Circle())
    }
}

/// A titled row that scrolls sideways.
struct Shelf<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            Text(title).font(.headline)
            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: 40) { content }
            }
            .scrollClipDisabled()
            .scrollIndicators(.hidden)
        }
        .focusSection()
    }
}

/// Something went wrong, or there is nothing here, and what to do about it.
struct Notice: View {
    let title: String
    let message: String
    var action = "Try again"
    var perform: (() -> Void)?

    var body: some View {
        VStack(spacing: 24) {
            Text(title).font(.title2.bold())
            Text(message).foregroundStyle(Theme.muted).multilineTextAlignment(.center).frame(maxWidth: 1000)
            if let perform { Button(action, action: perform).buttonStyle(ActionStyle(prominent: true)) }
        }
        .frame(maxWidth: .infinity, minHeight: 500, maxHeight: .infinity)
    }
}

struct Problem: View {
    let text: String?

    var body: some View {
        if let text { Text(text).font(.callout).foregroundStyle(Theme.warning).accessibilityIdentifier("problem") }
    }
}

struct QRCode: View {
    let text: String

    var body: some View {
        if let image = Self.make(text) {
            Image(decorative: image, scale: 1).interpolation(.none).resizable().scaledToFit().padding(24)
                .background(.white, in: RoundedRectangle(cornerRadius: 20))
        }
    }

    private static func make(_ text: String) -> CGImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        return filter.outputImage.flatMap { CIContext().createCGImage($0, from: $0.extent) }
    }
}

func durationText(_ milliseconds: Int?) -> String? {
    guard let milliseconds, milliseconds >= 60_000 else { return nil }
    let minutes = milliseconds / 60_000
    return minutes < 60 ? "\(minutes) min" : minutes % 60 == 0 ? "\(minutes / 60) h" : "\(minutes / 60) h \(minutes % 60) min"
}
