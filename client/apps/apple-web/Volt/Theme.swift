import CoreText
import SwiftUI

/// VOLT's colours, corners and title font, the same as in web-ui/src/controls.css.
/// The iPhone, iPad and Mac app and the Apple TV app both use this file.
enum Theme {
    static let accent = Color(red: 0x5F / 255, green: 0xD3 / 255, blue: 0xD0 / 255)
    static let accentPressed = Color(red: 0x58 / 255, green: 0x9C / 255, blue: 0x95 / 255)
    static let background = Color(red: 0x0B / 255, green: 0x0C / 255, blue: 0x12 / 255)
    static let surface = Color(red: 0x16 / 255, green: 0x18 / 255, blue: 0x1F / 255)
    static let line = Color(red: 0x2A / 255, green: 0x2D / 255, blue: 0x38 / 255)
    static let text = Color(red: 0xF4 / 255, green: 0xF5 / 255, blue: 0xF0 / 255)
    static let muted = Color(red: 0xA6 / 255, green: 0xAA / 255, blue: 0xB8 / 255)
    static let warning = Color(red: 0xFF / 255, green: 0xB5 / 255, blue: 0x47 / 255)

    static let fieldRadius: CGFloat = 10
    static let posterRadius: CGFloat = 12
    static let cardRadius: CGFloat = 18

    /// For the titles of screens and films only. Everything else uses the system's font.
    static func title(_ size: CGFloat, relativeTo style: Font.TextStyle = .title) -> Font {
        _ = titleFont
        return .custom("Unbounded-ExtraBold", size: size, relativeTo: style)
    }

    private static let titleFont: Void = {
        guard let file = Bundle.main.url(forResource: "Unbounded-ExtraBold", withExtension: "ttf") else { return }
        CTFontManagerRegisterFontsForURL(file as CFURL, .process, nil)
    }()
}
