// swift-tools-version:5.9
// Only for testing the parts of the app without a screen, on any computer: `swift test`.
// The app itself is built from VoltTV.xcodeproj, which compiles the same files.
import PackageDescription

let package = Package(
    name: "VoltTVCore",
    platforms: [.tvOS(.v17), .macOS(.v13)],
    targets: [
        .target(name: "VoltTVCore", path: "VoltTV/Core"),
        .testTarget(name: "VoltTVCoreTests", dependencies: ["VoltTVCore"], path: "CoreTests"),
    ]
)
