' What this Roku can play, in the form the server's playback planner reads. Anything else
' arrives as a stream that the server converts.
function PlaybackProfile(quality as string) as object
    device = CreateObject("roDeviceInfo")
    videoCodecs = [{ "codec": "h264", "profiles": ["baseline", "main", "high"], "maxLevel": invalid }]
    hevc = device.CanDecodeVideo({ "codec": "hevc" }).result = true
    if hevc
        profiles = ["main"]
        if device.CanDecodeVideo({ "codec": "hevc", "profile": "main 10" }).result = true then profiles.push("main10")
        videoCodecs.push({ "codec": "hevc", "profiles": profiles, "maxLevel": invalid })
    end if
    if device.CanDecodeVideo({ "codec": "vp9" }).result = true then videoCodecs.push({ "codec": "vp9", "profiles": [], "maxLevel": invalid })
    if device.CanDecodeVideo({ "codec": "av1" }).result = true then videoCodecs.push({ "codec": "av1", "profiles": ["main"], "maxLevel": invalid })

    audioCodecs = []
    for each codec in [["aac", 2], ["mp3", 2], ["alac", 2], ["flac", 2], ["ac3", 6], ["eac3", 8], ["dts", 6]]
        ' Sound that only a TV or receiver can decode is passed on to it.
        plays = device.CanDecodeAudio({ "codec": codec[0], "chcnt": codec[1] }).result = true
        if not plays then plays = device.CanDecodeAudio({ "codec": codec[0], "chcnt": codec[1], "passthru": 1 }).result = true
        if plays
            channels = codec[1]
            if codec[0] = "aac" and device.CanDecodeAudio({ "codec": "aac", "chcnt": 6 }).result = true then channels = 6
            audioCodecs.push({ "codec": codec[0], "maxChannels": channels })
        end if
    end for
    if audioCodecs.count() = 0 or audioCodecs[0]["codec"] <> "aac" then audioCodecs.unshift({ "codec": "aac", "maxChannels": 2 })

    screen = device.GetDisplayProperties()
    dolbyVision = screen.DolbyVision = true and hevc
    dolbyProfiles = []
    if dolbyVision then dolbyProfiles = [{ "profile": 5, "maxLevel": 9 }, { "profile": 8, "maxLevel": 9 }]
    width = 1920
    height = 1080
    if hevc and Left(device.GetVideoMode(), 5) = "2160p"
        width = 3840
        height = 2160
    end if
    profile = {
        "browserFamily": "volt_roku",
        "browserVersion": "roku",
        "supportedDirectPlayContainers": ["mp4", "m4v", "mov", "mkv"],
        "supportedVideoCodecs": videoCodecs,
        "supportedAudioCodecs": audioCodecs,
        "supportsNativeHls": true,
        "supportsManagedHls": false,
        "supportsNativeAudioTracks": false,
        "supportsTextSubtitles": true,
        "supportsImageSubtitles": false,
        "supportsHdr": screen.Hdr10 = true and hevc,
        "supportsDolbyVision": dolbyVision,
        "supportedDolbyVisionProfiles": dolbyProfiles,
        "maxWidth": width,
        "maxHeight": height,
        "maxVideoBitDepth": 10,
        "maxVideoFrameRateMillifps": 60000,
        "supportsInterlacedVideo": false,
        "supportsHlsFmp4": true
    }
    return LimitQuality(profile, quality)
end function

' A ceiling on the picture. It never promises the server anything this Roku can't play.
function LimitQuality(profile as object, quality as string) as object
    ' Not offered to people: the original file failed to play, so have the server convert it.
    if quality = "convert" then profile["supportedDirectPlayContainers"] = []
    ceilings = { "1080": [1920, 1080, 10000000], "720": [1280, 720, 4000000], "480": [854, 480, 1500000] }
    ceiling = ceilings[quality]
    if ceiling <> invalid
        if ceiling[0] < profile["maxWidth"] then profile["maxWidth"] = ceiling[0]
        if ceiling[1] < profile["maxHeight"] then profile["maxHeight"] = ceiling[1]
        profile["maxBitrateBps"] = ceiling[2]
    end if
    return profile
end function

function QualityChoices() as object
    return [{ id: "auto", text: "Automatic" }, { id: "1080", text: "1080p" }, { id: "720", text: "720p" }, { id: "480", text: "480p" }]
end function

function QualityName(quality as string) as string
    for each choice in QualityChoices()
        if choice.id = quality then return choice.text
    end for
    return "Converted"
end function
