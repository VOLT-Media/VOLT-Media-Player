import AVFoundation
import AVKit
import VideoToolbox

/// What AVPlayer on this device can play, in the form the server's playback planner reads.
/// Anything else, such as MKV files or DTS audio, arrives as an HLS stream instead.
enum NativeProfile {
    struct Capabilities {
        var av1: Bool
        var hdr: Bool
        var dolbyVision: Bool
        var pictureInPicture: Bool

        static var current: Capabilities {
            #if os(iOS) || os(tvOS)
            let dolbyVision = AVPlayer.eligibleForHDRPlayback && AVPlayer.availableHDRModes.contains(.dolbyVision)
            #else
            // macOS does not say. Files with an HDR10 base layer still play in HDR.
            let dolbyVision = false
            #endif
            return Capabilities(
                av1: VTIsHardwareDecodeSupported(kCMVideoCodecType_AV1),
                hdr: AVPlayer.eligibleForHDRPlayback,
                dolbyVision: dolbyVision,
                pictureInPicture: AVPictureInPictureController.isPictureInPictureSupported())
        }
    }

    static func make(_ capabilities: Capabilities) -> [String: Any] {
        func video(_ codec: String, _ profiles: [String]) -> [String: Any] {
            ["codec": codec, "profiles": profiles, "maxLevel": NSNull()]
        }
        func audio(_ codec: String, _ channels: Int) -> [String: Any] {
            ["codec": codec, "maxChannels": channels]
        }
        var videoCodecs = [video("h264", ["baseline", "main", "high"]), video("hevc", ["main", "main10"])]
        if capabilities.av1 { videoCodecs.append(video("av1", ["main"])) }
        let dolbyVisionProfiles: [[String: Any]] = capabilities.dolbyVision
            ? [["profile": 5, "maxLevel": 9], ["profile": 8, "maxLevel": 9]] : []
        return [
            "browserFamily": "volt_avplayer",
            "browserVersion": "avfoundation",
            "supportedDirectPlayContainers": ["mp4", "m4v", "mov"],
            "supportedVideoCodecs": videoCodecs,
            "supportedAudioCodecs": [
                audio("aac", 8), audio("mp3", 2), audio("alac", 8), audio("flac", 8),
                audio("ac3", 6), audio("eac3", 8),
            ],
            "supportsNativeHls": true,
            "supportsManagedHls": false,
            "supportsPlaybackRate": true,
            "supportsPictureInPicture": capabilities.pictureInPicture,
            "supportsAirPlay": true,
            "supportsNativeAudioTracks": true,
            "supportsTextSubtitles": true,
            "supportsImageSubtitles": false,
            "supportsHdr": capabilities.hdr,
            "supportsDolbyVision": capabilities.dolbyVision,
            "supportedDolbyVisionProfiles": dolbyVisionProfiles,
            "maxWidth": 3840,
            "maxHeight": 2160,
            "maxVideoBitDepth": 10,
            "maxVideoFrameRateMillifps": 120_000,
            "maxVideoRefFrames": NSNull(),
            "supportsInterlacedVideo": false,
            "supportsVideoRotation": true,
            "supportsAnamorphicVideo": true,
            "maxBitrateBps": NSNull(),
            "bandwidthHintBps": NSNull(),
            "supportsHlsFmp4": true,
        ]
    }
}
