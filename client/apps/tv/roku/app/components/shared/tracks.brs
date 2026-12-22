' Which sound and subtitles to play. The same choices as VOLT's other players, so a person
' who sets them on a phone gets them here too.

' "eng", "en" and "en-US" are one language. Invalid for none.
function LanguageKey(code as dynamic) as dynamic
    if not HasText(code) then return invalid
    parts = CreateObject("roRegex", "^([a-z]{2,3})([-_].*)?$", "").match(LCase(code.trim()))
    if parts.count() < 2 or parts[1] = "und" then return invalid
    short = {
        "eng": "en", "fre": "fr", "fra": "fr", "ger": "de", "deu": "de", "spa": "es", "ita": "it", "jpn": "ja", "kor": "ko",
        "chi": "zh", "zho": "zh", "por": "pt", "rus": "ru", "dut": "nl", "nld": "nl", "swe": "sv", "nor": "no", "dan": "da",
        "fin": "fi", "pol": "pl", "tur": "tr", "ara": "ar", "hin": "hi", "heb": "he", "gre": "el", "ell": "el", "cze": "cs",
        "ces": "cs", "hun": "hu", "tha": "th", "vie": "vi", "ind": "id", "ukr": "uk", "rum": "ro", "ron": "ro", "bul": "bg",
        "hrv": "hr", "srp": "sr", "slo": "sk", "slk": "sk", "slv": "sl", "cat": "ca"
    }
    if short.doesExist(parts[1]) then return short[parts[1]]
    return parts[1]
end function

function LanguageName(code as dynamic) as string
    key = LanguageKey(code)
    if key = invalid then return ""
    names = {
        "en": "English", "fr": "French", "de": "German", "es": "Spanish", "it": "Italian", "ja": "Japanese", "ko": "Korean",
        "zh": "Chinese", "pt": "Portuguese", "ru": "Russian", "nl": "Dutch", "sv": "Swedish", "no": "Norwegian", "da": "Danish",
        "fi": "Finnish", "pl": "Polish", "tr": "Turkish", "ar": "Arabic", "hi": "Hindi", "he": "Hebrew", "el": "Greek",
        "cs": "Czech", "hu": "Hungarian", "th": "Thai", "vi": "Vietnamese", "id": "Indonesian", "uk": "Ukrainian", "ro": "Romanian",
        "bg": "Bulgarian", "hr": "Croatian", "sr": "Serbian", "sk": "Slovak", "sl": "Slovenian", "ca": "Catalan"
    }
    if names.doesExist(key) then return names[key]
    return UCase(key)
end function

function SameLanguage(one as dynamic, other as dynamic) as boolean
    first = LanguageKey(one)
    second = LanguageKey(other)
    if first = invalid or second = invalid then return first = invalid and second = invalid
    return first = second
end function

' A copy of what the person saved. Values this version doesn't know are left out.
function ReadPreferences(pairs as dynamic) as object
    saved = {}
    if pairs <> invalid
        for each pair in pairs
            saved[pair.key] = pair.value
        end for
    end if
    choices = {
        size: "medium", color: "white", background: "outline", position: "bottom", mode: "off",
        audioLanguage: invalid, subtitleLanguage: invalid, skipIntros: false, offsets: {}
    }
    allowed = {
        size: ["subtitleSize", ["small", "medium", "large", "huge"]],
        color: ["subtitleColor", ["white", "yellow", "cyan"]],
        background: ["subtitleBackground", ["outline", "shade", "solid"]],
        position: ["subtitlePosition", ["bottom", "raised", "top"]],
        mode: ["subtitleMode", ["off", "always", "foreign"]]
    }
    for each name in allowed
        for each value in allowed[name][1]
            if saved[allowed[name][0]] = value then choices[name] = value
        end for
    end for
    choices.audioLanguage = LanguageKey(saved["audioLanguage"])
    choices.subtitleLanguage = LanguageKey(saved["subtitleLanguage"])
    choices.skipIntros = saved["skipIntros"] = "always"
    if HasText(saved["subtitleOffsets"])
        offsets = ParseJson(saved["subtitleOffsets"])
        if type(offsets) = "roAssociativeArray" then choices.offsets = offsets
    end if
    return choices
end function

function IsCommentary(track as object) as boolean
    return HasText(track.title) and Instr(1, LCase(track.title), "commentary") > 0
end function

function StandardAudio(tracks as object) as object
    for each track in tracks
        if track.isDefault then return track
    end for
    if tracks.count() > 0 then return tracks[0]
    return invalid
end function

function FullSubtitles(tracks as object, language as dynamic) as object
    other = invalid
    for each track in tracks
        if not track.isForced and (language = invalid or SameLanguage(track.language, language))
            if not track.isSdh and not IsCommentary(track) then return track
            if other = invalid then other = track
        end if
    end for
    return other
end function

' Invalid audio keeps the file's own, invalid subtitles means none. Subtitles that would make
' the server convert the whole video are never turned on by themselves.
function ChooseTracks(audioTracks as object, subtitleTracks as object, choices as object) as object
    chosen = invalid
    standard = StandardAudio(audioTracks)
    if choices.audioLanguage <> invalid and standard <> invalid and not SameLanguage(standard.language, choices.audioLanguage)
        for each track in audioTracks
            if SameLanguage(track.language, choices.audioLanguage) and (chosen = invalid or (IsCommentary(chosen) and not IsCommentary(track))) then chosen = track
        end for
    end if
    playing = invalid
    if chosen <> invalid
        playing = LanguageKey(chosen.language)
    else if standard <> invalid
        playing = LanguageKey(standard.language)
    end if

    showable = []
    for each track in subtitleTracks
        if (track.status = "READY" or track.status = "PENDING") and not track.requiresTranscode then showable.push(track)
    end for
    subtitle = invalid
    if choices.mode = "always"
        subtitle = FullSubtitles(showable, choices.subtitleLanguage)
    else if choices.mode = "foreign"
        understood = choices.audioLanguage
        if understood = invalid then understood = choices.subtitleLanguage
        if understood <> invalid and playing <> invalid
            if playing <> understood
                subtitle = FullSubtitles(showable, choices.subtitleLanguage)
            else
                ' Only the lines in another language need translating.
                for each track in showable
                    if subtitle = invalid and track.isForced and SameLanguage(track.language, playing) then subtitle = track
                end for
            end if
        end if
    end if
    result = { audio: invalid, subtitle: invalid }
    if chosen <> invalid then result.audio = chosen.streamIndex
    if subtitle <> invalid then result.subtitle = subtitle.streamIndex
    return result
end function

function AudioLabel(track as object, index as integer) as string
    layout = ""
    if track.channels <> invalid
        if track.channels >= 7
            layout = "7.1 surround"
        else if track.channels >= 3
            layout = "5.1 surround"
        else if track.channels = 2
            layout = "Stereo"
        else if track.channels = 1
            layout = "Mono"
        end if
    end if
    return JoinText([TrackName(track, "Track " + (index + 1).toStr()), layout], "  ·  ")
end function

function SubtitleLabel(track as object, index as integer) as string
    parts = [TrackName(track, "Subtitles " + (index + 1).toStr())]
    if track.isForced then parts.push("Foreign dialogue only")
    if track.isSdh then parts.push("For the deaf and hard of hearing")
    return JoinText(parts, "  ·  ")
end function

function TrackName(track as object, other as string) as string
    language = LanguageName(track.language)
    if language = "" then return TextOr(track.title, other)
    if HasText(track.title) and LCase(track.title) <> LCase(language) and LCase(track.title) <> LCase(track.language) then return language + "  ·  " + track.title
    return language
end function
